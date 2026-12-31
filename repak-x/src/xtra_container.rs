//! repakxtra: checks a decrypted container against the encrypted one before anything is replaced: tables byte for byte, every block decrypted and unpacked
//! only the encryption may differ, since each block is decrypted where it sits. decrypt_copy and encrypt_copy write a copy the checks then judge
use std::fs::File;
use std::path::Path;

use aes::cipher::{BlockDecrypt, KeyInit};

const ENCRYPTED: u8 = 2;
// a chunk id's last byte
const MEMORY_MAPPED: u8 = 4;
const CONTAINER_HEADER: u8 = 6;
/// The name Unreal writes for the only compression the game's containers use.
const OODLE: &str = "Oodle";

/// checks the stored extent of every compression block, padding included; signed and unsigned containers read the same way
pub(crate) fn check_payload(utoc: &Path, toc: &[u8]) -> Result<(), String> {
    let invalid = "Invalid IoStore block or partition table";
    if toc.len() < 144 || !toc.starts_with(b"-==--==--==--==-") { return Err(invalid.into()); }
    let n = |at| u32::from_le_bytes(toc[at..at + 4].try_into().unwrap()) as u64;
    let version = toc[16];
    let partitions = if version < 3 { 1 } else { n(52) };
    let span = if version < 3 { u64::MAX } else { u64::from_le_bytes(toc[88..96].try_into().unwrap()) };
    if n(20) < 144 || n(32) != 12 || partitions == 0 || span == 0 { return Err(invalid.into()); }
    let mut at = n(20) + n(24) * 22;
    if version >= 4 { at += n(84) * 4; }
    if version >= 5 { at += n(96) * 4; }
    let start = usize::try_from(at).map_err(|_| invalid)?;
    let end = usize::try_from(at + n(28) * 12).map_err(|_| invalid)?;
    let table = toc.get(start..end).ok_or(invalid)?;
    let mut sizes = Vec::new();
    for i in 0..partitions {
        let file = if i == 0 { utoc.with_extension("ucas") } else {
            utoc.with_file_name(format!("{}_s{i}.ucas", utoc.file_stem().unwrap_or_default().to_string_lossy()))
        };
        let handle = File::open(&file).map_err(|e| format!("Could not read {}: {e}", file.display()))?;
        let meta = handle.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() { return Err(format!("Missing payload file {}", file.display())); }
        sizes.push(meta.len());
    }
    for block in table.chunks_exact(12) {
        let offset = u64::from_le_bytes([block[0], block[1], block[2], block[3], block[4], 0, 0, 0]);
        let size = u32::from_le_bytes([block[5], block[6], block[7], 0]) as u64;
        let stored = if toc[80] & ENCRYPTED != 0 { size.next_multiple_of(16) } else { size };
        let part = usize::try_from(offset / span).map_err(|_| invalid)?;
        let end = offset % span + stored;
        if end > span || sizes.get(part).is_none_or(|len| end > *len) {
            return Err(format!("A block in {} extends past .ucas partition {part}", utoc.display()));
        }
    }
    Ok(())
}

/// One compression block: where it is in the .ucas, its size there, its size unpacked, and its method (0: not compressed).
#[derive(Clone, Copy, Debug)]
struct Block {
    at: u64,
    packed: usize,
    size: usize,
    method: u8,
}

/// A .utoc's tables (FIoStoreTocHeader and what follows it).
struct Toc {
    bytes: Vec<u8>,
    /// where the chunk ids start
    header: usize,
    partitions: u32,
    block_size: u64,
    chunks: Vec<(u64, u64)>,
    blocks: Vec<Block>,
    methods: Vec<String>,
    block_table: usize,
    directory: std::ops::Range<usize>,
}

impl Toc {
    fn read(path: &Path) -> Result<Toc, String> {
        Toc::parse(std::fs::read(path).map_err(|e| format!("Its .utoc could not be read ({e})"))?).ok_or_else(|| "Its .utoc is not one this can read".into())
    }

    fn parse(bytes: Vec<u8>) -> Option<Toc> {
        let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        if !bytes.starts_with(b"-==--==--==--==-") {
            return None;
        }
        let version = *bytes.get(16)?;
        let n = |at: usize| u32_at(at).map(|v| v as usize);
        let (header, chunks, blocks, block_entry, methods, method_len) = (n(20)?, n(24)?, n(28)?, n(32)?, n(36)?, n(40)?);
        let (block_size, dir_len, partitions) = (n(44)? as u64, n(48)?, u32_at(52)?);
        let (seeds, overflow) = (n(84)?, n(96)?);
        // a signed container has more tables here: the tool refuses it, and so does this
        if block_entry != 12 || header < 144 || bytes[80] & 4 != 0 {
            return None;
        }
        let mut at = header.checked_add(chunks.checked_mul(12)?)?;
        let offsets = at;
        at = at.checked_add(chunks.checked_mul(10)?)?;
        // perfect hash seeds (version 4), and the chunks without one (version 5)
        at = at.checked_add(if version >= 4 { seeds.checked_mul(4)? } else { 0 })?;
        at = at.checked_add(if version >= 5 { overflow.checked_mul(4)? } else { 0 })?;
        let block_table = at;
        at = at.checked_add(blocks.checked_mul(12)?)?;
        let method_table = at;
        at = at.checked_add(methods.checked_mul(method_len)?)?;
        let directory = at..at.checked_add(dir_len)?;
        if directory.end > bytes.len() {
            return None;
        }
        let be40 = |b: &[u8]| b.iter().fold(0u64, |v, x| v << 8 | *x as u64);
        let chunks = bytes[offsets..offsets + chunks * 10].chunks_exact(10).map(|c| (be40(&c[..5]), be40(&c[5..]))).collect();
        let le24 = |b: &[u8]| b[0] as usize | (b[1] as usize) << 8 | (b[2] as usize) << 16;
        let blocks = bytes[block_table..method_table].chunks_exact(12).map(|b| Block {
            at: le24(&b[..3]) as u64 | (b[3] as u64) << 24 | (b[4] as u64) << 32,
            packed: le24(&b[5..8]),
            size: le24(&b[8..11]),
            method: b[11],
        }).collect();
        let methods = bytes[method_table..directory.start].chunks_exact(method_len.max(1))
            .map(|m| String::from_utf8_lossy(m).trim_end_matches('\0').to_string()).collect();
        Some(Toc { header, partitions, block_size, chunks, blocks, methods, block_table, directory, bytes })
    }
}

/// Every chunk of a plain (decrypted) container by its id, unpacked: to compare two engines' copies.
#[cfg(test)]
pub(crate) fn plain_chunks(utoc: &Path, unpack: &dyn Fn(&[u8], usize) -> Option<Vec<u8>>) -> Result<std::collections::BTreeMap<Vec<u8>, Vec<u8>>, String> {
    let t = Toc::read(utoc)?;
    let mut f = File::open(utoc.with_extension("ucas")).map_err(|e| e.to_string())?;
    let mut out = std::collections::BTreeMap::new();
    for (i, (at, len)) in t.chunks.iter().enumerate() {
        let mut data = Vec::new();
        for b in &t.blocks[(at / t.block_size) as usize..(at + len).div_ceil(t.block_size) as usize] {
            let raw = read_at(&mut f, b.at, b.packed)?;
            data.extend(if b.method == 0 { raw } else { unpack(&raw, b.size).ok_or("a block does not unpack")? });
        }
        let from = (at % t.block_size) as usize;
        out.insert(t.bytes[t.header + i * 12..t.header + i * 12 + 12].to_vec(), data[from..from + *len as usize].to_vec());
    }
    Ok(out)
}

/// test helper: a container with uncompressed blocks, encrypted in place or not, since only the old engine takes the encrypted kind
#[cfg(test)]
pub(crate) fn store_raw(plain: &Path, to: &Path, key_hex: Option<&str>, unpack: &dyn Fn(&[u8], usize) -> Option<Vec<u8>>) {
    use aes::cipher::BlockEncrypt;
    let cipher = key_hex.map(|k| aes::Aes256::new_from_slice(&(0..32).map(|i| u8::from_str_radix(&k[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>()).unwrap());
    let t = Toc::read(plain).unwrap();
    let mut f = File::open(plain.with_extension("ucas")).unwrap();
    let mut bytes = t.bytes.clone();
    let table = t.directory.start - t.methods.len() * 32 - t.blocks.len() * 12;
    let mut cas = Vec::new();
    for (i, b) in t.blocks.iter().enumerate() {
        let raw = read_at(&mut f, b.at, b.packed).unwrap();
        let mut data = if b.method == 0 { raw } else { unpack(&raw, b.size).unwrap() };
        data.resize(b.size.next_multiple_of(16), 0);
        if let Some(c) = &cipher { data.chunks_exact_mut(16).for_each(|x| c.encrypt_block(aes::Block::from_mut_slice(x))) }
        let e = &mut bytes[table + i * 12..table + i * 12 + 12];
        e[..5].copy_from_slice(&(cas.len() as u64).to_le_bytes()[..5]);
        e[5..8].copy_from_slice(&(b.size as u32).to_le_bytes()[..3]);
        e[11] = 0;
        cas.extend(data);
    }
    if cipher.is_some() { bytes[80] |= ENCRYPTED }
    std::fs::write(to, bytes).unwrap();
    std::fs::write(to.with_extension("ucas"), cas).unwrap();
}

/// what the new engine leaves to the old one: a container in several parts, or one with no compressed block to check the key on
pub(crate) fn old_engine(utoc: &Path) -> Result<bool, String> {
    let t = Toc::read(utoc)?;
    Ok(t.partitions > 1 || !t.blocks.iter().any(|b| b.method != 0 && b.packed > 0))
}

fn decrypt(cipher: &aes::Aes256, data: &mut [u8]) {
    for b in data.chunks_exact_mut(16) {
        cipher.decrypt_block(aes::Block::from_mut_slice(b));
    }
}

fn cipher_of(key_hex: &str) -> Result<aes::Aes256, String> {
    let key = crate::xtra_iostore_read::key_from_hex(key_hex).ok_or("No key")?;
    aes::Aes256::new_from_slice(&key).map_err(|_| "No key".into())
}

/// `utoc`'s tables and its open .ucas, when this can write a copy of it: one part, with chunks.
fn to_copy(utoc: &Path, encrypted: bool) -> Result<(Toc, File), String> {
    let t = Toc::read(utoc)?;
    if t.partitions > 1 || t.chunks.is_empty() || t.block_size == 0 || (t.bytes[80] & ENCRYPTED != 0) != encrypted {
        return Err("It is a container this cannot copy".into());
    }
    let f = File::open(crate::xtra_bundle::companion(utoc, "ucas")).map_err(|e| format!("Its .ucas could not be opened ({e})"))?;
    Ok((t, f))
}

fn new_ucas(utoc: &Path) -> Result<std::io::BufWriter<File>, String> {
    File::create(crate::xtra_bundle::companion(utoc, "ucas")).map(|f| std::io::BufWriter::with_capacity(1 << 20, f)).map_err(not_written)
}

fn not_written(e: impl std::fmt::Display) -> String {
    format!("The copy could not be written ({e})")
}

/// Writes `src` decrypted as `out`, every block where it was. ECB tells nothing of a wrong key: only read_back says it came out right.
pub(crate) fn decrypt_copy(src: &Path, out: &Path, key_hex: &str) -> Result<(), String> {
    use std::io::Write;
    let cipher = cipher_of(key_hex)?;
    let (mut t, mut from) = to_copy(src, true)?;
    let total = from.metadata().map_err(|e| e.to_string())?.len();
    let mut to = new_ucas(out)?;
    let mut done = 0u64;
    let mut blocks = t.blocks.clone();
    blocks.sort_by_key(|b| b.at);
    // the last one is empty: what follows the blocks is copied as the bytes between them are
    for (at, len) in blocks.iter().map(|b| (b.at, b.packed.next_multiple_of(16))).chain([(total, 0)]) {
        if at < done || at + len as u64 > total {
            return Err("Its blocks overlap or run past its end".into());
        }
        while done < at {
            let n = (at - done).min(1 << 20);
            to.write_all(&read_at(&mut from, done, n as usize)?).map_err(not_written)?;
            done += n;
        }
        let mut data = read_at(&mut from, at, len)?;
        decrypt(&cipher, &mut data);
        to.write_all(&data).map_err(not_written)?;
        done += len as u64;
    }
    to.into_inner().map_err(not_written)?;
    let list = &mut t.bytes[t.directory.clone()];
    if !plain_index(list) && list.len() % 16 == 0 {
        decrypt(&cipher, list);
    }
    t.bytes[80] &= !ENCRYPTED;
    std::fs::write(out, &t.bytes).map_err(not_written)
}

/// Writes `src` encrypted as `out`: each block keeps its compressed bytes, padded to 16, one after the other.
pub(crate) fn encrypt_copy(src: &Path, out: &Path, key_hex: &str) -> Result<(), String> {
    use aes::cipher::BlockEncrypt;
    use std::io::Write;
    let cipher = cipher_of(key_hex)?;
    let encrypt = |data: &mut Vec<u8>| {
        data.resize(data.len().next_multiple_of(16), 0);
        data.chunks_exact_mut(16).for_each(|b| cipher.encrypt_block(aes::Block::from_mut_slice(b)));
    };
    let (mut t, mut from) = to_copy(src, false)?;
    if t.bytes[t.header..][..t.chunks.len() * 12].chunks_exact(12).any(|id| id[11] == MEMORY_MAPPED) {
        return Err("It has memory-mapped chunks".into());
    }
    let mut to = new_ucas(out)?;
    let mut at = 0u64;
    for (i, b) in t.blocks.iter().enumerate() {
        let mut data = read_at(&mut from, b.at, b.packed)?;
        encrypt(&mut data);
        to.write_all(&data).map_err(not_written)?;
        t.bytes[t.block_table + i * 12..][..5].copy_from_slice(&at.to_le_bytes()[..5]);
        at += data.len() as u64;
    }
    if at >> 40 != 0 {
        return Err("It is too large".into());
    }
    to.into_inner().map_err(not_written)?;
    let mut list = t.bytes[t.directory.clone()].to_vec();
    encrypt(&mut list);
    t.bytes[48..52].copy_from_slice(&u32::try_from(list.len()).map_err(not_written)?.to_le_bytes());
    t.bytes.splice(t.directory.clone(), list);
    t.bytes[64..80].fill(0); // the key's id: the game's own
    t.bytes[80] |= ENCRYPTED;
    std::fs::write(out, &t.bytes).map_err(not_written)
}

/// A plain directory index opens with the mount point: a length, then that many bytes of text ending in a null.
fn plain_index(d: &[u8]) -> bool {
    let Some(len) = d.get(..4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])) else { return false };
    let Some(text) = usize::try_from(len).ok().filter(|l| (1..=1024).contains(l)).and_then(|l| d.get(4..4 + l)) else { return false };
    text.ends_with(&[0]) && text[..text.len() - 1].iter().all(|c| (0x20..0x7f).contains(c))
}

/// the chunks a plain directory index names: after the mount point, folders (16 bytes each), then files (12 each, the chunk last)
fn named_chunks(d: &[u8]) -> Option<std::collections::HashSet<u32>> {
    let u32_at = |at: usize| d.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let folders = 4 + u32_at(0)? as usize;
    let files = (u32_at(folders)? as usize).checked_mul(16)?.checked_add(folders + 4)?;
    let first = files.checked_add(4)?;
    d.get(first..first.checked_add((u32_at(files)? as usize).checked_mul(12)?)?)
        .map(|f| f.chunks_exact(12).map(|e| u32::from_le_bytes([e[8], e[9], e[10], e[11]])).collect())
}

/// Two plain directory indexes with the same content: only the padding at the end may differ.
fn same_list(a: &[u8], b: &[u8]) -> bool {
    let n = a.len().min(b.len());
    a[..n] == b[..n] && a[n..].iter().chain(&b[n..]).all(|x| *x == 0)
}

fn read_at(f: &mut File, at: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek};
    let mut buf = vec![0; len];
    f.seek(std::io::SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut buf)).map_err(|e| format!("Its .ucas could not be read ({e})"))?;
    Ok(buf)
}

/// compares decrypted out with encrypted src chunk by chunk: how many read back, or what is wrong; unpack is Oodle
pub(crate) fn read_back(src: &Path, out: &Path, key_hex: &str, unpack: &dyn Fn(&[u8], usize) -> Option<Vec<u8>>) -> Result<usize, String> {
    let bad = |what: &str| format!("The decrypted copy failed its check ({what})");
    let key: Vec<u8> = (0..key_hex.len() / 2).filter_map(|i| u8::from_str_radix(key_hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let cipher = aes::Aes256::new_from_slice(&key).map_err(|_| bad("no key"))?;
    let (a, b) = (Toc::read(src)?, Toc::read(out)?);
    // 1. the tables: every byte the same, but for the Encrypted flag and the file list
    let (head, tail) = (a.directory.start, a.directory.end);
    if a.bytes.len() != b.bytes.len() || a.directory != b.directory {
        return Err(bad("its tables have another size"));
    }
    if a.bytes[80] & ENCRYPTED == 0 || b.bytes[80] != a.bytes[80] & !ENCRYPTED {
        return Err(bad("its flags"));
    }
    if a.bytes[..80] != b.bytes[..80] || a.bytes[81..head] != b.bytes[81..head] || a.bytes[tail..] != b.bytes[tail..] {
        return Err(bad("its tables differ"));
    }
    if a.partitions > 1 || a.chunks.is_empty() || a.block_size == 0 {
        return Err(bad("a container this cannot check"));
    }
    // 2. the file list, in plain text: without one the game could not read it
    let mut list = a.bytes[head..tail].to_vec();
    if !plain_index(&list) && list.len() % 16 == 0 {
        decrypt(&cipher, &mut list);
    }
    if !plain_index(&list) || list != b.bytes[head..tail] {
        return Err(bad("its file list"));
    }
    // every file has its name there, as the old engine asks: only the container's own header has none
    let kinds: Vec<u8> = a.bytes[a.header..a.header + a.chunks.len() * 12].chunks_exact(12).map(|id| id[11]).collect();
    if kinds.contains(&MEMORY_MAPPED) {
        return Err(bad("memory-mapped chunks"));
    }
    let named = named_chunks(&list).ok_or_else(|| bad("its file list"))?;
    if kinds.iter().enumerate().any(|(i, k)| *k != CONTAINER_HEADER && !named.contains(&(i as u32))) {
        return Err(bad("a file without a name"));
    }
    // 3. every chunk lies in blocks that are there
    for (at, len) in &a.chunks {
        let (first, end) = ((at / a.block_size) as usize, at.checked_add(*len).ok_or_else(|| bad("a chunk's place"))?.div_ceil(a.block_size) as usize);
        let blocks = a.blocks.get(first..end.max(first)).ok_or_else(|| bad("a chunk outside its blocks"))?;
        if *len > 0 && blocks.iter().map(|b| b.size as u64).sum::<u64>() < (at % a.block_size) + len {
            return Err(bad("a chunk longer than its blocks"));
        }
    }
    // 4. every block: the source's, decrypted here, is the copy's, and it unpacks. Bytes between blocks stay as they were
    let open = |p: &Path| File::open(crate::xtra_bundle::companion(p, "ucas")).map_err(|e| format!("Its .ucas could not be opened ({e})"));
    let (mut sf, mut of) = (open(src)?, open(out)?);
    let len = |f: &File| f.metadata().map(|m| m.len()).map_err(|e| e.to_string());
    let total = len(&sf)?;
    if total != len(&of)? {
        return Err(bad("its .ucas has another size"));
    }
    let same_gap = |sf: &mut File, of: &mut File, mut from: u64, to: u64| -> Result<(), String> {
        while from < to {
            let n = (to - from).min(1 << 20) as usize;
            if read_at(sf, from, n)? != read_at(of, from, n)? {
                return Err(bad("bytes outside its blocks"));
            }
            from += n as u64;
        }
        Ok(())
    };
    let mut blocks = a.blocks.clone();
    blocks.sort_by_key(|b| b.at);
    let mut done = 0u64;
    for b in &blocks {
        let whole = b.packed.next_multiple_of(16);
        if b.at < done || b.at + whole as u64 > total {
            return Err(bad("blocks that overlap or run past its end"));
        }
        same_gap(&mut sf, &mut of, done, b.at)?;
        done = b.at + whole as u64;
        let mut want = read_at(&mut sf, b.at, whole)?;
        decrypt(&cipher, &mut want);
        if want != read_at(&mut of, b.at, whole)? {
            return Err(bad("a block's bytes"));
        }
        let data = &want[..b.packed];
        let reads = match b.method {
            0 => b.packed == b.size,
            m if a.methods.get(m as usize - 1).is_some_and(|n| n == OODLE) => unpack(data, b.size).is_some_and(|u| u.len() == b.size),
            _ => false,
        };
        if !reads {
            return Err(bad("a block that does not unpack"));
        }
    }
    same_gap(&mut sf, &mut of, done, total)?;
    Ok(a.chunks.len())
}

/// two containers hold the same chunks with the same bytes, whatever their compression; a multi-part one is refused
pub(crate) fn same_chunks(a: &Path, b: &Path, key_hex: &str, unpack: &dyn Fn(&[u8], usize) -> Option<Vec<u8>>) -> Result<usize, String> {
    let key: Vec<u8> = (0..key_hex.len() / 2).filter_map(|i| u8::from_str_radix(key_hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let cipher = aes::Aes256::new_from_slice(&key).map_err(|_| "No key")?;
    use std::io::{BufReader, Read};
    // Matching chunk order lets both payloads stream sequentially, even with thousands of small packages.
    fn ids(t: &Toc) -> &[u8] { &t.bytes[t.header..t.header + t.chunks.len() * 12] }
    struct Payload {
        file: BufReader<File>,
        next: u64,
    }
    let open = |p: &Path| -> Result<(Toc, Payload), String> {
        let t = Toc::read(p)?;
        if t.partitions > 1 || t.block_size == 0 {
            return Err("It is a container in several parts, which cannot be checked".into());
        }
        let mut seen = std::collections::HashSet::with_capacity(t.chunks.len());
        if t.chunks.is_empty() || !ids(&t).chunks_exact(12).all(|id| seen.insert(id)) {
            return Err("The copy does not hold every file of the mod. The mod was not changed".into());
        }
        let f = File::open(crate::xtra_bundle::companion(p, "ucas")).map_err(|e| format!("Its .ucas could not be opened ({e})"))?;
        Ok((t, Payload { file: BufReader::with_capacity(256 << 10, f), next: 0 }))
    };
    let chunk = |t: &Toc, f: &mut Payload, i: usize| -> Option<Vec<u8>> {
        let (at, len) = t.chunks[i];
        let blocks = t.blocks.get((at / t.block_size) as usize..at.checked_add(len)?.div_ceil(t.block_size) as usize)?;
        let mut data = Vec::new();
        for b in blocks {
            let n = if t.bytes[80] & ENCRYPTED != 0 { b.packed.next_multiple_of(16) } else { b.packed };
            if b.at != f.next {
                f.file.seek_relative(i64::try_from(b.at).ok()? - i64::try_from(f.next).ok()?).ok()?;
            }
            let mut raw = vec![0; n];
            f.file.read_exact(&mut raw).ok()?;
            f.next = b.at.checked_add(n as u64)?;
            if t.bytes[80] & ENCRYPTED != 0 {
                decrypt(&cipher, &mut raw);
            }
            raw.truncate(b.packed);
            let part = match b.method {
                0 => raw,
                m if t.methods.get(m as usize - 1).is_some_and(|n| n == OODLE) => unpack(&raw, b.size)?,
                _ => return None,
            };
            if data.is_empty() { data = part; } else { data.extend(part); }
        }
        let from = (at % t.block_size) as usize;
        if from == 0 && data.len() as u64 == len { Some(data) } else { Some(data.get(from..from.checked_add(len as usize)?)?.to_vec()) }
    };
    let ((ta, mut fa), (tb, mut fb)) = (open(a)?, open(b)?);
    if ta.chunks.len() != tb.chunks.len() {
        return Err("The copy does not hold every file of the mod. The mod was not changed".into());
    }
    // a file list names its files by their place among the chunks: another order with the same list gives a file another's bytes
    // only the same order and the same list gives each name its own chunk
    let list = |t: &Toc| {
        let mut l = t.bytes[t.directory.clone()].to_vec();
        if !plain_index(&l) && l.len() % 16 == 0 {
            decrypt(&cipher, &mut l);
        }
        l
    };
    let (la, lb) = (list(&ta), list(&tb));
    if ids(&ta) != ids(&tb) || la.len().abs_diff(lb.len()) >= 16 || !same_list(&la, &lb) {
        return Err("The copy's file list does not match the mod's. The mod was not changed".into());
    }
    for i in 0..ta.chunks.len() {
        match (chunk(&ta, &mut fa, i), chunk(&tb, &mut fb, i)) {
            (Some(x), Some(y)) if x == y => {}
            _ => return Err("A file of the mod could not be read back the same from the copy. The mod was not changed".into()),
        }
    }
    Ok(ta.chunks.len())
}

/// Oodle, the copy UAssetTool already loaded (it loads only builds whose hash it knows); None when not loaded, so the check fails
#[cfg(windows)]
pub(crate) fn oodle() -> Option<impl Fn(&[u8], usize) -> Option<Vec<u8>>> {
    type Decompress = unsafe extern "system" fn(*const u8, isize, *mut u8, isize, i32, i32, i32, usize, isize, usize, usize, usize, isize, i32) -> isize;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut std::ffi::c_void;
        fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
    }
    // SAFETY: two C strings, and a function pointer of the signature UAssetTool calls the same export with
    let f = unsafe {
        let module = GetModuleHandleA(c"oo2core_9_win64.dll".as_ptr().cast());
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, c"OodleLZ_Decompress".as_ptr().cast());
        if f.is_null() {
            return None;
        }
        std::mem::transmute::<*mut std::ffi::c_void, Decompress>(f)
    };
    Some(move |data: &[u8], size: usize| {
        let mut out = vec![0u8; size];
        // SAFETY: both buffers live through the call, with their own lengths, and fuzzSafe (1) keeps it inside them
        let n = unsafe { f(data.as_ptr(), data.len() as isize, out.as_mut_ptr(), size as isize, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0) };
        (n == size as isize).then_some(out)
    })
}
#[cfg(not(windows))]
pub(crate) fn oodle() -> Option<fn(&[u8], usize) -> Option<Vec<u8>>> {
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;
    use std::path::PathBuf;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const BLOCK: usize = 64;

    /// The tests' "Oodle": the data with every byte flipped, twice over ("ab" unpacks to "ABAB").
    fn unpack(data: &[u8], size: usize) -> Option<Vec<u8>> {
        let out: Vec<u8> = data.iter().chain(data).map(|b| b ^ 0x20).collect();
        (out.len() == size).then_some(out)
    }

    /// Writes a container (and its decrypted form) with one block a chunk, block i compressed when `packed(i)`.
    pub(crate) fn make(dir: &Path, chunks: usize, partitions: u32, packed: impl Fn(usize) -> bool) -> (PathBuf, PathBuf) {
        let cipher = aes::Aes256::new_from_slice(&(0..32).collect::<Vec<u8>>()).unwrap();
        let encrypt = |d: &mut [u8]| d.chunks_exact_mut(16).for_each(|b| cipher.encrypt_block(aes::Block::from_mut_slice(b)));
        // the mount point, no folder, and a file for each chunk but the last (the container's header)
        let mut index = b"\x0a\0\0\0../../../\0".to_vec();
        index.extend(0u32.to_le_bytes());
        index.extend((chunks as u32 - 1).to_le_bytes());
        for i in 0..chunks as u32 - 1 {
            index.extend([[0xff; 4], [0xff; 4], i.to_le_bytes()].concat());
        }
        index.resize(index.len().next_multiple_of(16), 7);
        let mut toc = b"-==--==--==--==-".to_vec();
        toc.resize(144, 0);
        toc[16] = 5;
        for (at, v) in [(20, 144u32), (24, chunks as u32), (28, chunks as u32), (32, 12), (36, 1), (40, 32), (44, BLOCK as u32), (48, index.len() as u32), (52, partitions)] {
            toc[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        toc[80] = 1 | 2 | 8;
        for i in 0..chunks {
            toc.extend([i as u8; 11]);
            toc.push(if i + 1 == chunks { CONTAINER_HEADER } else { 1 });
        }
        for i in 0..chunks {
            toc.extend_from_slice(&((i * BLOCK) as u64).to_be_bytes()[3..]);
            toc.extend_from_slice(&(BLOCK as u64).to_be_bytes()[3..]);
        }
        let (mut plain, mut secret) = (Vec::new(), Vec::new());
        for i in 0..chunks {
            let n = if packed(i) { BLOCK / 2 } else { BLOCK };
            let mut data: Vec<u8> = (0..n).map(|x| (x + i * 3) as u8).collect();
            let at = plain.len() as u64;
            plain.extend_from_slice(&data);
            encrypt(&mut data);
            secret.extend_from_slice(&data);
            for f in [&mut plain, &mut secret] {
                f.extend_from_slice(&[9; 16]); // a gap no block holds
            }
            toc.extend_from_slice(&at.to_le_bytes()[..5]);
            toc.extend_from_slice(&(n as u32).to_le_bytes()[..3]);
            toc.extend_from_slice(&(BLOCK as u32).to_le_bytes()[..3]);
            toc.push(packed(i) as u8);
        }
        toc.extend_from_slice(b"Oodle");
        toc.resize(toc.len() + 27, 0);
        let mut out_toc = toc.clone();
        out_toc[80] &= !ENCRYPTED;
        out_toc.extend_from_slice(&index);
        encrypt(&mut index);
        toc.extend_from_slice(&index);
        for t in [&mut toc, &mut out_toc] {
            t.extend((0..chunks * 33).map(|i| i as u8)); // the chunk hashes
        }
        let (src, out) = (dir.join("src.utoc"), dir.join("out.utoc"));
        for (p, d) in [(&src, &toc), (&out, &out_toc), (&src.with_extension("ucas"), &secret), (&out.with_extension("ucas"), &plain)] {
            std::fs::write(p, d).unwrap();
        }
        (src, out)
    }

    #[test]
    fn round_two_blocks_must_fit_their_own_partition() {
        let dir = tempfile::tempdir().unwrap();
        let (_, toc) = make(dir.path(), 2, 2, |_| false);
        let mut b = std::fs::read(&toc).unwrap();
        let span = BLOCK + 16; // make() leaves a 16-byte gap after every block
        b[88..96].copy_from_slice(&(span as u64).to_le_bytes());
        let cas = toc.with_extension("ucas");
        let second = toc.with_file_name("out_s1.ucas");
        let data = std::fs::read(&cas).unwrap();
        std::fs::write(&cas, &data[..span]).unwrap();
        assert!(check_payload(&toc, &b).is_err());
        std::fs::write(&second, &data[span..span + BLOCK]).unwrap();
        check_payload(&toc, &b).unwrap();
        std::fs::write(second, &data[span..span + BLOCK - 1]).unwrap();
        assert!(check_payload(&toc, &b).unwrap_err().contains("partition 1"));
    }

    #[test]
    fn a_true_copy_reads_back_every_chunk() {
        let d = tempfile::tempdir().unwrap();
        let (src, out) = make(d.path(), 5, 1, |i| i % 2 == 0);
        assert_eq!(read_back(&src, &out, KEY, &unpack), Ok(5));
        // a file list that was never encrypted stays as it is
        let mut t = std::fs::read(&src).unwrap();
        let plain = std::fs::read(&out).unwrap();
        let dir = Toc::read(&src).unwrap().directory;
        t[dir.clone()].copy_from_slice(&plain[dir]);
        std::fs::write(&src, t).unwrap();
        assert_eq!(read_back(&src, &out, KEY, &unpack), Ok(5));
    }

    #[test]
    fn copies_written_here_are_decrypted_and_encrypted_right() {
        let d = tempfile::tempdir().unwrap();
        let (src, plain) = make(d.path(), 5, 1, |i| i % 2 == 0);
        let at = |name: &str| d.path().join(name);
        let both = |p: &Path| (std::fs::read(p).unwrap(), std::fs::read(p.with_extension("ucas")).unwrap());
        decrypt_copy(&src, &at("ours.utoc"), KEY).unwrap();
        assert!(both(&at("ours.utoc")) == both(&plain), "every byte, the gaps between blocks too");
        assert_eq!(read_back(&src, &at("ours.utoc"), KEY, &unpack), Ok(5));
        decrypt_copy(&src, &at("wrong.utoc"), &"ff".repeat(32)).unwrap();
        assert!(read_back(&src, &at("wrong.utoc"), KEY, &unpack).is_err(), "a wrong key is caught by the check");
        // a file list that needs padding, and blocks that do
        let mut t = std::fs::read(&plain).unwrap();
        let toc = Toc::read(&plain).unwrap();
        let short = toc.directory.len() - 3;
        t[48..52].copy_from_slice(&(short as u32).to_le_bytes());
        t.drain(toc.directory.end - 3..toc.directory.end);
        t[toc.block_table + 5] -= 5;
        std::fs::write(&plain, t).unwrap();
        let odd = |data: &[u8], size: usize| if data.len() % 16 == 0 { unpack(data, size) } else { Some(data.iter().cycle().take(size).copied().collect()) };
        encrypt_copy(&plain, &at("secret.utoc"), KEY).unwrap();
        assert_eq!(same_chunks(&plain, &at("secret.utoc"), KEY, &odd), Ok(5));
        let secret = Toc::read(&at("secret.utoc")).unwrap();
        assert_eq!((secret.bytes[80] & ENCRYPTED, secret.directory.len() % 16, secret.blocks.iter().all(|b| b.at % 16 == 0)), (ENCRYPTED, 0, true));
        assert!(!plain_index(&secret.bytes[secret.directory.clone()]));
        // and back
        decrypt_copy(&at("secret.utoc"), &at("again.utoc"), KEY).unwrap();
        assert_eq!(read_back(&at("secret.utoc"), &at("again.utoc"), KEY, &odd), Ok(5));
        // what the tool keeps, and a cut .ucas
        assert!(decrypt_copy(&plain, &at("no.utoc"), KEY).is_err() && encrypt_copy(&src, &at("no.utoc"), KEY).is_err());
        let (two, _) = make(d.path(), 2, 2, |_| true);
        assert!(decrypt_copy(&two, &at("no.utoc"), KEY).is_err());
        let (src, _) = make(d.path(), 2, 1, |_| true);
        let cas = std::fs::read(src.with_extension("ucas")).unwrap();
        std::fs::write(src.with_extension("ucas"), &cas[..cas.len() - 40]).unwrap();
        assert!(decrypt_copy(&src, &at("no.utoc"), KEY).is_err());
    }

    #[test]
    fn every_changed_byte_of_the_copy_is_caught() {
        let d = tempfile::tempdir().unwrap();
        let (src, out) = make(d.path(), 3, 1, |i| i != 1);
        for file in [out.clone(), out.with_extension("ucas")] {
            let good = std::fs::read(&file).unwrap();
            for i in 0..good.len() {
                let mut bad = good.clone();
                bad[i] ^= 1;
                std::fs::write(&file, &bad).unwrap();
                assert!(read_back(&src, &out, KEY, &unpack).is_err(), "byte {i} of {}", file.display());
            }
            for cut in [0, good.len() - 1] {
                std::fs::write(&file, &good[..cut]).unwrap();
                assert!(read_back(&src, &out, KEY, &unpack).is_err(), "cut to {cut}");
            }
            std::fs::write(&file, &good).unwrap();
        }
        assert_eq!(read_back(&src, &out, KEY, &unpack), Ok(3));
        std::fs::remove_file(out.with_extension("ucas")).unwrap();
        assert!(read_back(&src, &out, KEY, &unpack).is_err());
    }

    #[test]
    fn a_file_without_a_name_and_a_mapped_chunk_are_refused() {
        let d = tempfile::tempdir().unwrap();
        for (kind, why) in [(1, "without a name"), (MEMORY_MAPPED, "memory-mapped")] {
            let (src, out) = make(d.path(), 3, 1, |_| true);
            for p in [&src, &out] {
                let mut t = std::fs::read(p).unwrap();
                t[144 + 2 * 12 + 11] = kind; // the last chunk, which the list does not name
                std::fs::write(p, t).unwrap();
            }
            assert!(read_back(&src, &out, KEY, &unpack).unwrap_err().contains(why));
        }
    }

    #[test]
    fn a_wrong_key_is_caught_even_when_the_copy_agrees_with_it() {
        let d = tempfile::tempdir().unwrap();
        let (src, out) = make(d.path(), 2, 1, |_| true);
        // the copy decrypted with a wrong key, checked with that same key: the blocks agree and do not unpack
        let wrong = "ff".repeat(32);
        let cipher = aes::Aes256::new_from_slice(&[0xff; 32]).unwrap();
        let t = Toc::read(&src).unwrap();
        let mut cas = std::fs::read(src.with_extension("ucas")).unwrap();
        for b in &t.blocks {
            decrypt(&cipher, &mut cas[b.at as usize..b.at as usize + b.packed.next_multiple_of(16)]);
        }
        std::fs::write(out.with_extension("ucas"), cas).unwrap();
        assert!(read_back(&src, &out, &wrong, &|_, _| None).is_err());
        assert!(read_back(&src, &out, "not hex", &unpack).is_err());
        let e = read_back(&src, &out, KEY, &unpack).unwrap_err();
        assert!(!e.to_lowercase().contains(KEY), "an error never carries the key");
    }

    #[test]
    fn a_copy_that_lost_or_changed_a_chunk_is_not_the_same() {
        let (d, e) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (src, out) = make(d.path(), 4, 1, |i| i % 2 == 0);
        assert_eq!(same_chunks(&src, &out, KEY, &unpack), Ok(4), "the encrypted and the plain form of one mod");
        let (other, _) = make(e.path(), 3, 1, |i| i % 2 == 0);
        assert!(same_chunks(&src, &other, KEY, &unpack).is_err(), "a chunk left out");
        // Even matching lists must identify each chunk exactly once.
        let mut repeated = std::fs::read(&other).unwrap();
        let h = Toc::read(&other).unwrap().header;
        repeated.copy_within(h..h + 12, h + 12);
        std::fs::write(&other, repeated).unwrap();
        assert!(same_chunks(&other, &other, KEY, &unpack).is_err(), "repeated id");
        // the same chunks in another order, with the old file list
        {
            let mut t = std::fs::read(&out).unwrap();
            let toc = Toc::read(&out).unwrap();
            for (table, n) in [(toc.header, 12), (toc.header + 4 * 12, 10)] {
                for k in 0..n {
                    t.swap(table + k, table + n + k);
                }
            }
            let swapped = e.path().join("swapped.utoc");
            std::fs::write(&swapped, t).unwrap();
            std::fs::copy(out.with_extension("ucas"), swapped.with_extension("ucas")).unwrap();
            assert!(same_chunks(&src, &swapped, KEY, &unpack).unwrap_err().contains("file list"));
        }
        let cas = out.with_extension("ucas");
        let good = std::fs::read(&cas).unwrap();
        for b in &Toc::read(&out).unwrap().blocks {
            let mut bad = good.clone();
            bad[b.at as usize] ^= 1;
            std::fs::write(&cas, bad).unwrap();
            assert!(same_chunks(&src, &out, KEY, &unpack).is_err(), "a changed block at {}", b.at);
        }
        std::fs::write(&cas, &good[..good.len() - 40]).unwrap();
        assert!(same_chunks(&src, &out, KEY, &unpack).is_err(), "a cut .ucas");
        std::fs::write(&cas, &good[..good.len() - 40]).unwrap();
        assert!(same_chunks(&out, &out, KEY, &unpack).is_err(), "a source that does not read is never called the same");
        let (two, _) = make(e.path(), 3, 2, |_| true);
        assert!(same_chunks(&two, &two, KEY, &unpack).is_err(), "several parts");
    }

    #[test]
    fn the_old_engine_keeps_its_two_kinds() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(old_engine(&make(d.path(), 2, 1, |i| i == 1).0), Ok(false), "one compressed block is enough");
        assert_eq!(old_engine(&make(d.path(), 2, 1, |_| false).0), Ok(true), "no compressed block");
        let (src, out) = make(d.path(), 2, 2, |_| true);
        assert_eq!(old_engine(&src), Ok(true), "two parts");
        assert!(read_back(&src, &out, KEY, &unpack).is_err(), "and the check never passes one");
        std::fs::write(&src, b"-==--==--==--==-").unwrap();
        assert!(old_engine(&src).is_err(), "a cut table is an error, never a guess");
    }

    type Compress = unsafe extern "system" fn(i32, *const u8, isize, *mut u8, i32, usize, usize, usize, usize, isize) -> isize;

    #[cfg(windows)]
    fn oodle_compress() -> Compress {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
            fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
        }
        let path = crate::xtra_iostore_read::verified_oodle().expect("a pinned Oodle build");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a library with a pinned hash, and the export's signature as UAssetTool declares it
        unsafe {
            let lib = LoadLibraryW(wide.as_ptr());
            assert!(!lib.is_null());
            let f = GetProcAddress(lib, c"OodleLZ_Compress".as_ptr().cast());
            assert!(!f.is_null(), "this Oodle build has no OodleLZ_Compress");
            std::mem::transmute::<*mut std::ffi::c_void, Compress>(f)
        }
    }

    /// R3: every block of the batch's output containers packed again at each setting, timed, sized, written out and read back
    #[cfg(windows)]
    #[test]
    #[ignore = "needs RX_BATCH (kept batch runs), RX_PAKS (the game's Paks) and RX_R3_OUT"]
    fn compression_settings_on_the_batch() {
        use rayon::prelude::*;
        use std::time::Instant;
        let key = crate::install_mod::AES_KEY_HEX;
        let cipher = aes::Aes256::new_from_slice(&(0..32).map(|i| u8::from_str_radix(&key[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>()).unwrap();
        let compress = oodle_compress();
        let unpack = super::oodle().expect("Oodle loaded above");
        let batch = PathBuf::from(std::env::var("RX_BATCH").unwrap());
        let out = PathBuf::from(std::env::var("RX_R3_OUT").unwrap());
        let pack = |c: i32, level: i32, raw: &[u8]| -> Vec<u8> {
            let mut buf = vec![0u8; raw.len() * 2 + 65536];
            // SAFETY: twice the input plus 64 KB is more than Oodle ever writes for one block
            let n = unsafe { compress(c, raw.as_ptr(), raw.len() as isize, buf.as_mut_ptr(), level, 0, 0, 0, 0, 0) };
            assert!(n > 0);
            buf.truncate(n as usize);
            buf
        };
        // each container: its toc and every block unpacked
        let mut packs = Vec::new();
        for e in std::fs::read_dir(&batch).unwrap().flatten() {
            let utoc = e.path().join("stage").join("fixed.utoc");
            if !utoc.exists() {
                println!("{} made no container", e.file_name().to_string_lossy());
                continue;
            }
            let t = Toc::read(&utoc).unwrap();
            let encrypted = t.bytes[80] & ENCRYPTED != 0;
            let mut f = File::open(utoc.with_extension("ucas")).unwrap();
            let raw: Vec<Vec<u8>> = t.blocks.iter().map(|b| {
                let mut d = read_at(&mut f, b.at, if encrypted { b.packed.next_multiple_of(16) } else { b.packed }).unwrap();
                if encrypted { decrypt(&cipher, &mut d) }
                d.truncate(b.packed);
                if b.method == 0 { d } else { unpack(&d, b.size).unwrap() }
            }).collect();
            packs.push((e.file_name().to_string_lossy().to_string(), utoc, t, raw, encrypted));
        }
        let blocks: Vec<&Vec<u8>> = packs.iter().flat_map(|p| &p.3).collect();
        let total: usize = blocks.iter().map(|b| b.len()).sum();
        let shipped: u64 = packs.iter().map(|p| std::fs::metadata(p.1.with_extension("ucas")).unwrap().len()).sum();
        println!("{} containers, {} blocks, {} bytes unpacked, {} bytes of .ucas as shipped, encrypted: {:?}", packs.len(), blocks.len(), total, shipped, packs.iter().map(|p| p.4).collect::<Vec<_>>());
        // (label, compressor, level); level 0 is no compression
        let settings = [("Kraken Normal (now)", 8, 4), ("Kraken Fast", 8, 3), ("Kraken VeryFast", 8, 2), ("Kraken SuperFast", 8, 1), ("Kraken HyperFast1", 8, -1), ("Mermaid Normal", 9, 4), ("Selkie Normal", 11, 4), ("uncompressed", 0, 0)];
        let mut ids = std::collections::BTreeMap::new();
        for (label, c, level) in settings {
            if c == 0 { continue }
            let s = pack(c, level, blocks[0]);
            ids.insert(s[1] & 0x7f, label.split(' ').next().unwrap());
        }
        println!("stream byte 1 by compressor: {ids:?}");
        let mut times: Vec<Vec<f64>> = vec![Vec::new(); settings.len()];
        let mut serial = vec![0f64; settings.len()];
        let mut sizes = vec![0usize; settings.len()];
        let mut unpack_ms = vec![0f64; settings.len()];
        for round in 0..5 {
            for (i, (_, c, level)) in settings.iter().enumerate() {
                if *c == 0 { continue }
                let t0 = Instant::now();
                let packed: Vec<Vec<u8>> = blocks.par_iter().map(|b| pack(*c, *level, b)).collect();
                times[i].push(t0.elapsed().as_secs_f64());
                if round == 0 {
                    // the writer keeps a block as it is when packing does not make it smaller
                    sizes[i] = packed.iter().zip(&blocks).map(|(p, b)| p.len().min(b.len())).sum();
                    let t1 = Instant::now();
                    blocks.iter().for_each(|b| { pack(*c, *level, b); });
                    serial[i] = t1.elapsed().as_secs_f64();
                    let t2 = Instant::now();
                    for (p, b) in packed.iter().zip(&blocks) {
                        if p.len() < b.len() { assert_eq!(&unpack(p, b.len()).unwrap(), *b) }
                    }
                    unpack_ms[i] = t2.elapsed().as_secs_f64() * 1000.0;
                }
            }
        }
        sizes[settings.len() - 1] = total;
        let now = sizes[0] as f64;
        println!("| Setting | Size | vs now | Pack, 12 threads, median [range] | Pack, 1 thread | Unpack, 1 thread |");
        for (i, (label, c, _)) in settings.iter().enumerate() {
            let mut t = times[i].clone();
            t.sort_by(f64::total_cmp);
            let cell = if *c == 0 { "0".to_string() } else { format!("{:.0} ms [{:.0}-{:.0}]", t[2] * 1000.0, t[0] * 1000.0, t[4] * 1000.0) };
            println!("| {label} | {} | {:+.1}% | {cell} | {:.0} ms | {:.0} ms |", sizes[i], (sizes[i] as f64 / now - 1.0) * 100.0, serial[i] * 1000.0, unpack_ms[i]);
        }
        // each setting written as a container, unencrypted, then read back by the app's own reader against the shipped one
        std::fs::create_dir_all(&out).unwrap();
        for (label, c, level) in settings {
            let tag: String = label.chars().filter(char::is_ascii_alphanumeric).collect();
            let mut ok = 0;
            for (name, utoc, t, raw, _) in &packs {
                let mut bytes = t.bytes.clone();
                bytes[80] &= !ENCRYPTED;
                let table = t.directory.start - t.methods.len() * 32 - t.blocks.len() * 12;
                let mut cas = Vec::new();
                for (i, b) in raw.iter().enumerate() {
                    let p = if c == 0 { b.clone() } else { pack(c, level, b) };
                    let (data, method) = if p.len() < b.len() { (p, 1u8) } else { (b.clone(), 0) };
                    let e = &mut bytes[table + i * 12..table + i * 12 + 12];
                    e[..5].copy_from_slice(&(cas.len() as u64).to_le_bytes()[..5]);
                    e[5..8].copy_from_slice(&(data.len() as u32).to_le_bytes()[..3]);
                    e[11] = method;
                    cas.extend(data);
                }
                let mut dir = t.bytes[t.directory.clone()].to_vec();
                if !plain_index(&dir) && dir.len() % 16 == 0 { decrypt(&cipher, &mut dir) }
                bytes[t.directory.clone()].copy_from_slice(&dir);
                let to = out.join(format!("{name}-{tag}.utoc"));
                std::fs::write(&to, &bytes).unwrap();
                std::fs::write(to.with_extension("ucas"), &cas).unwrap();
                let read = same_chunks(utoc, &to, key, &unpack).and_then(|n| check_payload(&to, &bytes).map(|()| n));
                if read.is_ok() { ok += 1 } else { println!("{name} {label}: {read:?}") }
            }
            println!("{label}: the app's reader reads {ok} of {} back the same", packs.len());
            assert_eq!(ok, packs.len(), "{label}: not every container read back the same");
        }
        // what the shipped containers use: their method names, how many blocks are stored as they are, and which compressor packed a sample
        let Ok(paks) = std::env::var("RX_PAKS") else { return };
        let mut stack = vec![PathBuf::from(paks)];
        let mut tally: std::collections::BTreeMap<(bool, String), [usize; 3]> = Default::default();
        let mut kinds: std::collections::BTreeMap<(bool, u8), usize> = Default::default();
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { stack.push(p); continue }
                if p.extension().is_none_or(|x| x != "utoc") { continue }
                let modded = p.to_string_lossy().contains("~mods");
                // a signed container keeps its signatures after the method names, so its block table reads the same with the flag cleared
                let Ok(mut raw) = std::fs::read(&p) else { continue };
                if raw.len() > 80 { raw[80] &= !4 }
                let Some(t) = Toc::parse(raw) else { println!("unread: {}", p.display()); continue };
                let entry = tally.entry((modded, t.methods.join("+"))).or_default();
                entry[0] += 1;
                entry[1] += t.blocks.iter().filter(|b| b.method == 0).count();
                entry[2] += t.blocks.len();
                let Ok(mut f) = File::open(p.with_extension("ucas")) else { continue };
                for b in t.blocks.iter().filter(|b| b.method != 0 && b.packed >= 16).step_by(50).take(40) {
                    let Ok(mut head) = read_at(&mut f, b.at, 16) else { break };
                    if t.bytes[80] & ENCRYPTED != 0 { decrypt(&cipher, &mut head) }
                    *kinds.entry((modded, head[1] & 0x7f)).or_default() += 1;
                }
            }
        }
        println!("(mods folder, methods): [containers, blocks stored as is, blocks]");
        for (k, v) in &tally { println!("{k:?}: {v:?}") }
        println!("(mods folder, stream byte 1): sampled blocks {kinds:?}");
    }
}
