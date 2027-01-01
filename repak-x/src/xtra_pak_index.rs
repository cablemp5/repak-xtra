//! repakxtra: lists and unpacks a version 11 .pak as UAssetTool does, and anything unchecked gives None so it asks the tool.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};

use aes::cipher::{BlockDecrypt, KeyInit};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use uasset_toolkit::{PakListEntry, PakListResult};

const MAGIC: u32 = 0x5A6F12E1;
const FOOTER: u64 = 221;
/// No index part a mod's .pak holds comes near this; a damaged size never allocates more.
const MAX_PART: u64 = 64 << 20;
/// The most bytes the full paths of a listing take: a folder's name is stored once and repeated in each.
const MAX_PATHS: usize = 64 << 20;
/// The inherit-from-base mark a patch .pak puts on files it does not hold (UAssetTool skips them).
const INHERITED: u32 = 0x8000_0000;

/// Where a listed file's bytes lie.
struct Place {
    at: u64,
    stored: u64,
    size: u64,
    encrypted: bool,
    /// Which of the footer's compression methods, None when stored as it is
    method: Option<usize>,
    block: u32,
    /// Each compressed block's start and end, from `at`
    blocks: Vec<(u64, u64)>,
}

struct Pak {
    len: u64,
    listed: PakListResult,
    /// One for each of `listed.files`, in its order
    places: Vec<Place>,
    methods: Vec<String>,
}

/// What list_pak gives for `pak`, or None to ask UAssetTool.
pub(crate) fn list(pak: &Path, key: &[u8; 32]) -> Option<PakListResult> {
    open(pak, key).map(|p| p.listed)
}

/// Even old pak versions need the magic, version, index offset, size and hash.
pub(crate) fn has_footer(pak: &Path) -> bool {
    let Ok(mut f) = File::open(pak) else { return false };
    let Ok(meta) = f.metadata() else { return false };
    let len = meta.len();
    let size = len.min(FOOTER);
    read_at(&mut f, len - size, size, len)
        .is_some_and(|tail| tail.windows(44).any(|w| w.starts_with(&MAGIC.to_le_bytes())))
}

/// Every file of `pak` written under `out` as extract_pak_all writes them, and how many. None to ask UAssetTool, which writes over what is there.
pub(crate) fn unpack(pak: &Path, key: &[u8; 32], out: &Path) -> Option<usize> {
    std::fs::create_dir_all(out).ok()?;
    let one = |rel: &str, raw: Vec<u8>| {
        let to = out.join(rel);
        std::fs::create_dir_all(to.parent()?).ok()?;
        std::fs::write(to, raw).ok()
    };
    each(pak, key, one).map(|(_, done)| done.len())
}

/// What `f` makes of every file of `pak`, in the list's order, several read at once. None when one does not read, could leave a folder, or is refused by `f`.
pub(crate) fn each<T: Send>(pak: &Path, key: &[u8; 32], f: impl Fn(&str, Vec<u8>) -> Option<T> + Sync) -> Option<(PakListResult, Vec<T>)> {
    let p = open(pak, key)?;
    // files that share their bytes could ask for more memory than there is
    if p.places.iter().map(|p| p.stored).fold(0, u64::saturating_add) > p.len {
        return None;
    }
    let one = |file: &mut Option<File>, (e, place): (&PakListEntry, &Place)| {
        if !crate::xtra_extract::safe_entry(&e.path) {
            return None;
        }
        let raw = bytes(file.as_mut()?, p.len, place, &rooted(&p.listed.mount_point, &e.path), key, &p.methods)?;
        // the root folder is named "/", so a file in it reads "/name"
        f(e.path.strip_prefix('/').unwrap_or(&e.path), raw)
    };
    let done = p.listed.files.par_iter().zip(&p.places).map_init(|| File::open(pak).ok(), one).collect::<Option<Vec<T>>>()?;
    Some((p.listed, done))
}

/// One file of `pak` by its listed path, the last few file lists kept while their .pak stays the same. None to ask UAssetTool.
pub(crate) fn file(pak: &Path, key: &[u8; 32], path: &str) -> Option<Vec<u8>> {
    type Kept = (std::path::PathBuf, u64, std::time::SystemTime, Arc<Pak>);
    static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    const LISTS: usize = 8;
    let mut f = File::open(pak).ok()?;
    let m = f.metadata().ok()?;
    let (len, time) = (m.len(), m.modified().ok()?);
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let had = kept().iter().find(|(p, l, t, _)| p == pak && *l == len && *t == time).map(|k| k.3.clone());
    let p = match had {
        Some(p) => p,
        None => {
            let p = Arc::new(open(pak, key)?);
            let mut kept = kept();
            kept.retain(|k| k.0 != pak);
            if kept.len() == LISTS {
                kept.remove(0);
            }
            kept.push((pak.to_path_buf(), len, time, p.clone()));
            p
        }
    };
    // in the order the list was put in
    let upper = |s: &str| s.to_ascii_uppercase();
    let want = upper(path);
    let i = p.listed.files.binary_search_by(|e| upper(&e.path).cmp(&want)).ok().filter(|&i| p.listed.files[i].path == path)?;
    bytes(&mut f, p.len, &p.places[i], &rooted(&p.listed.mount_point, path), key, &p.methods)
}

/// The path the encrypted length is counted from: the mount point and the file's path, without the leading "../../../".
pub(crate) fn rooted(mount: &str, path: &str) -> String {
    let mut full = format!("{mount}/{path}");
    while full.contains("//") {
        full = full.replace("//", "/");
    }
    full.strip_prefix("../../../").map(str::to_string).unwrap_or(full)
}

/// How many of a file's first bytes the game's .pak files encrypt.
pub(crate) fn encrypted_len(rooted: &str) -> usize {
    let hash = crate::xtra_container_write::blake3(&[&[0x11, 0x22, 0x33, 0x44], rooted.to_ascii_lowercase().as_bytes()].concat());
    let n = u64::from_le_bytes(hash[..8].try_into().unwrap());
    #[allow(clippy::cast_possible_truncation)] // under 4 KB; the sum is never 0
    let n = (((n % 0x3d) * 63 + 319) & !63) as usize;
    n
}

fn bytes(f: &mut File, len: u64, p: &Place, rooted: &str, key: &[u8; 32], methods: &[String]) -> Option<Vec<u8>> {
    /// Far past any block size a packer uses; a damaged one never allocates more.
    const MAX_BLOCK: u32 = 16 << 20;
    /// Larger than any one file of a mod; a damaged size past it is not read here.
    const MAX_FILE: u64 = 1 << 30;
    if p.size == 0 {
        return Some(Vec::new());
    }
    let read = if p.encrypted { p.stored.checked_next_multiple_of(16)? } else { p.stored };
    if read > MAX_FILE || p.size > MAX_FILE {
        return None;
    }
    let mut data = read_at(f, p.at, read, len)?;
    if p.encrypted {
        let n = encrypted_len(rooted).min(data.len());
        decrypt(key, &mut data[..n]);
        data.truncate(usize::try_from(p.stored).ok()?);
    }
    let Some(method) = p.method else { return (p.stored == p.size).then_some(data) };
    let block = if p.block == 0 { 65536 } else { p.block };
    if block > MAX_BLOCK || p.size > p.blocks.len() as u64 * u64::from(block) {
        return None;
    }
    let mut raw = vec![0u8; usize::try_from(p.size).ok()?];
    let mut blocks = p.blocks.iter();
    for to in raw.chunks_mut(block as usize) {
        let &(from, end) = blocks.next()?;
        let from = data.get(usize::try_from(from).ok()?..usize::try_from(end).ok()?).filter(|b| !b.is_empty())?;
        match methods.get(method)?.to_ascii_lowercase().as_str() {
            "oodle" => (crate::xtra_iostore_read::oodle(from, to)? == to.len()).then_some(())?,
            "zlib" => {
                let mut z = flate2::read::ZlibDecoder::new(from);
                z.read_exact(to).ok()?;
                (z.read(&mut [0]).ok()? == 0).then_some(())?;
            }
            _ => return None,
        }
    }
    Some(raw)
}

fn open(pak: &Path, key: &[u8; 32]) -> Option<Pak> {
    let mut f = File::open(pak).ok()?;
    let len = f.metadata().ok()?.len();
    let footer = read_at(&mut f, len.checked_sub(FOOTER)?, FOOTER, len)?;
    let encrypted_index = footer[16] != 0;
    if u32::from_le_bytes(footer[17..21].try_into().ok()?) != MAGIC {
        return None;
    }
    let version = i32::from_le_bytes(footer[21..25].try_into().ok()?);
    if version != 11 {
        return None;
    }
    let index_at = u64::from_le_bytes(footer[25..33].try_into().ok()?);
    let index_size = u64::from_le_bytes(footer[33..41].try_into().ok()?);
    let index_hash: [u8; 20] = footer[41..61].try_into().ok()?;
    let index = part(&mut f, index_at, index_size, len, encrypted_index, key, &index_hash)?;
    let (listed, places) = parse(&mut f, &index, len, encrypted_index, key, version, pak)?;
    let methods = footer[61..].chunks(32).map(|m| String::from_utf8_lossy(m.split(|b| *b == 0).next().unwrap_or_default()).into_owned()).collect();
    Some(Pak { len, listed, places, methods })
}

fn parse(f: &mut File, b: &[u8], len: u64, encrypted: bool, key: &[u8; 32], version: i32, pak: &Path) -> Option<(PakListResult, Vec<Place>)> {
    let mut r = Reader { b, o: 0 };
    let mount_point = r.string()?;
    let _records = r.u32()?;
    let _seed = r.u64()?;
    let mut parts = [None, None];
    for p in &mut parts {
        if r.u32()? != 0 {
            let at = r.u64()?;
            let size = r.u64()?;
            let hash: [u8; 20] = r.bytes(20)?.try_into().ok()?;
            *p = Some((at, size, hash));
        }
    }
    let encoded_len = r.u32()? as usize;
    let encoded = r.bytes(encoded_len)?;
    let _unused = r.u32()?;
    let [phi, fdi] = parts;
    // the path hash index is only read through, as UAssetTool does: a damaged one fails there
    if let Some((at, size, hash)) = phi.filter(|p| p.1 > 0) {
        let phi = part(f, at, size, len, encrypted, key, &hash)?;
        let mut p = Reader { b: &phi, o: 0 };
        let count = p.u32()? as usize;
        p.bytes(count.checked_mul(12)?)?;
    }
    // without a directory index UAssetTool lists nothing; that case stays with it
    let (at, size, hash) = fdi.filter(|p| p.1 > 0)?;
    let fdi = part(f, at, size, len, encrypted, key, &hash)?;
    let mut d = Reader { b: &fdi, o: 0 };
    let mut files: Vec<(String, (PakListEntry, Place))> = Vec::new();
    let dirs = d.u32()?;
    let (mut blocks, mut paths) = (0, 0);
    for _ in 0..dirs {
        let dir = d.string()?;
        let count = d.u32()?;
        for _ in 0..count {
            let name = d.string()?;
            let offset = d.u32()?;
            if offset & INHERITED != 0 {
                continue;
            }
            paths += dir.len() + name.len();
            if paths > MAX_PATHS {
                return None;
            }
            let path = format!("{dir}{name}");
            let entry = encoded_entry(encoded, offset as usize, path.clone())?;
            // every entry has a block table of its own, so entries that share one never take more memory than the index has bytes for
            blocks += entry.1.blocks.len();
            if blocks > encoded.len() / 4 {
                return None;
            }
            files.push((path, entry));
        }
    }
    // a later entry of the same path replaces the earlier one, as in UAssetTool's map
    let mut seen = std::collections::HashMap::new();
    for (i, (p, _)) in files.iter().enumerate() {
        seen.insert(p.clone(), i);
    }
    let mut files: Vec<(PakListEntry, Place)> =
        files.into_iter().enumerate().filter(|(i, (p, _))| seen.get(p) == Some(i)).map(|(_, (_, e))| e).collect();
    // UAssetTool sorts ordinal ignoring case; only plain ASCII names with no two equal but for case sort the same here
    if files.iter().any(|(e, _)| !e.path.is_ascii()) {
        return None;
    }
    files.sort_by_cached_key(|(e, _)| e.path.to_ascii_uppercase());
    if files.windows(2).any(|w| w[0].0.path.eq_ignore_ascii_case(&w[1].0.path)) {
        return None;
    }
    let (files, places): (Vec<_>, Vec<_>) = files.into_iter().unzip();
    let listed = PakListResult {
        pak_path: pak.to_str()?.to_string(),
        version,
        mount_point,
        encrypted_index: encrypted,
        total_files: files.len(),
        filtered_count: files.len(),
        total_uncompressed_bytes: files.iter().try_fold(0u64, |n, e| n.checked_add(e.size))?,
        total_compressed_bytes: files.iter().try_fold(0u64, |n, e| n.checked_add(e.compressed_size))?,
        files,
    };
    Some((listed, places))
}

/// Every field is read, not only the kept sizes and flags, so an entry UAssetTool would fail on is refused here too.
fn encoded_entry(encoded: &[u8], at: usize, path: String) -> Option<(PakListEntry, Place)> {
    let mut r = Reader { b: encoded.get(at..)?, o: 0 };
    let bits = r.u32()?;
    let slot = (bits >> 23) & 0x3F;
    let encrypted = bits & (1 << 22) != 0;
    let blocks = (bits >> 6) & 0xFFFF;
    let block = if bits & 0x3F == 0x3F { r.u32()? } else { (bits & 0x3F) << 11 };
    let wide = |r: &mut Reader, safe: bool| if safe { r.u32().map(u64::from) } else { r.u64() };
    let offset = wide(&mut r, bits & (1 << 31) != 0)?;
    let size = wide(&mut r, bits & (1 << 30) != 0)?;
    let compressed_size = if slot > 0 { wide(&mut r, bits & (1 << 29) != 0)? } else { size };
    // the file's own header comes before its bytes, and lists the blocks once more when it is compressed
    let header = 53 + if slot > 0 { 4 + 16 * u64::from(blocks) } else { 0 };
    let blocks = if blocks == 1 && !encrypted {
        vec![(0, compressed_size)]
    } else {
        let mut from = 0u64;
        let sizes = r.bytes(blocks as usize * 4)?.chunks_exact(4).map(|b| u64::from(u32::from_le_bytes(b.try_into().unwrap())));
        sizes
            .map(|n| {
                let block = (from, from + n);
                from += if encrypted { n.next_multiple_of(16) } else { n };
                block
            })
            .collect()
    };
    let method = (slot as usize).checked_sub(1);
    let place = Place { at: offset.checked_add(header)?, stored: compressed_size, size, encrypted, method, block, blocks };
    Some((PakListEntry { path, size, compressed_size, encrypted, compressed: slot > 0 }, place))
}

/// An index part: read, decrypted when the index is, and checked against its hash.
fn part(f: &mut File, at: u64, size: u64, len: u64, encrypted: bool, key: &[u8; 32], hash: &[u8; 20]) -> Option<Vec<u8>> {
    if size > MAX_PART {
        return None;
    }
    let mut b = read_at(f, at, size, len)?;
    if encrypted {
        b.resize(b.len().div_ceil(16) * 16, 0);
        decrypt(key, &mut b);
    }
    // the hash covers the part as stored once decrypted, padding included
    (Sha1::digest(&b).as_slice() == hash).then_some(b)
}

fn read_at(f: &mut File, at: u64, size: u64, len: u64) -> Option<Vec<u8>> {
    if at.checked_add(size)? > len {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0u8; usize::try_from(size).ok()?];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// AES-256 ECB the way the game's .pak files use it (repak's utils.rs): the key and each block in 4-byte words reversed.
fn decrypt(key: &[u8; 32], data: &mut [u8]) {
    let mut k = *key;
    k.chunks_exact_mut(4).for_each(|w| w.reverse());
    let cipher = aes::Aes256::new(&k.into());
    for block in data.chunks_exact_mut(16) {
        block.chunks_exact_mut(4).for_each(|w| w.reverse());
        cipher.decrypt_block(block.into());
        block.chunks_exact_mut(4).for_each(|w| w.reverse());
    }
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n)?)?;
        self.o += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
    /// UAssetTool reads nothing for a length of 0 or less, and mods never write wide (negative) ones, so both are refused.
    fn string(&mut self) -> Option<String> {
        let n = i32::from_le_bytes(self.bytes(4)?.try_into().ok()?);
        if n <= 0 {
            return None;
        }
        let b = self.bytes(n as usize)?;
        let (last, text) = b.split_last()?;
        if *last != 0 {
            return None;
        }
        std::str::from_utf8(text).ok().map(str::to_string)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;

    const KEY: [u8; 32] = [7; 32];

    fn fstring(s: &str) -> Vec<u8> {
        let mut b = ((s.len() + 1) as i32).to_le_bytes().to_vec();
        b.extend_from_slice(s.as_bytes());
        b.push(0);
        b
    }

    fn encrypt(key: &[u8; 32], data: &mut Vec<u8>) {
        data.resize(data.len().div_ceil(16) * 16, 0);
        let mut k = *key;
        k.chunks_exact_mut(4).for_each(|w| w.reverse());
        let cipher = aes::Aes256::new(&k.into());
        for block in data.chunks_exact_mut(16) {
            block.chunks_exact_mut(4).for_each(|w| w.reverse());
            cipher.encrypt_block(block.into());
            block.chunks_exact_mut(4).for_each(|w| w.reverse());
        }
    }

    /// A version 11 .pak holding `files` (directory, name, uncompressed size), its index encrypted or not.
    pub(crate) fn pak(files: &[(&str, &str, u32)], encrypted: bool) -> Vec<u8> {
        let mut encoded = Vec::new();
        let mut fdi_dirs: Vec<(String, Vec<(String, u32)>)> = Vec::new();
        for (dir, name, size) in files {
            let at = encoded.len() as u32;
            // offset, size safe; no compression; block size bits 0
            encoded.extend_from_slice(&((1u32 << 31) | (1 << 30)).to_le_bytes());
            encoded.extend_from_slice(&0u32.to_le_bytes());
            encoded.extend_from_slice(&size.to_le_bytes());
            match fdi_dirs.iter_mut().find(|d| d.0 == *dir) {
                Some(d) => d.1.push((name.to_string(), at)),
                None => fdi_dirs.push((dir.to_string(), vec![(name.to_string(), at)])),
            }
        }
        pak_of(&encoded, &fdi_dirs, encrypted)
    }

    fn pak_of(encoded: &[u8], fdi_dirs: &[(String, Vec<(String, u32)>)], encrypted: bool) -> Vec<u8> {
        let mut out = vec![0u8; 64]; // stand-in data
        let mut fdi = (fdi_dirs.len() as u32).to_le_bytes().to_vec();
        for (dir, names) in fdi_dirs {
            fdi.extend(fstring(dir));
            fdi.extend_from_slice(&(names.len() as u32).to_le_bytes());
            for (n, at) in names {
                fdi.extend(fstring(n));
                fdi.extend_from_slice(&at.to_le_bytes());
            }
        }
        let mut phi = 0u32.to_le_bytes().to_vec();
        let stored = |part: &mut Vec<u8>, out: &mut Vec<u8>| -> (u64, u64, [u8; 20]) {
            if encrypted {
                // the hash is of the decrypted part, padding included
                part.resize(part.len().div_ceil(16) * 16, 0);
            }
            let hash: [u8; 20] = Sha1::digest(&part[..]).into();
            let mut b = part.clone();
            if encrypted {
                encrypt(&KEY, &mut b);
            }
            let at = out.len() as u64;
            out.extend_from_slice(&b);
            (at, b.len() as u64, hash)
        };
        let (phi_at, phi_size, phi_hash) = stored(&mut phi, &mut out);
        let (fdi_at, fdi_size, fdi_hash) = stored(&mut fdi, &mut out);
        let mut index = fstring("../../../");
        index.extend_from_slice(&(fdi_dirs.iter().map(|d| d.1.len()).sum::<usize>() as u32).to_le_bytes());
        index.extend_from_slice(&0u64.to_le_bytes());
        for (at, size, hash) in [(phi_at, phi_size, phi_hash), (fdi_at, fdi_size, fdi_hash)] {
            index.extend_from_slice(&1u32.to_le_bytes());
            index.extend_from_slice(&at.to_le_bytes());
            index.extend_from_slice(&size.to_le_bytes());
            index.extend_from_slice(&hash);
        }
        index.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        index.extend_from_slice(encoded);
        index.extend_from_slice(&0u32.to_le_bytes());
        let (index_at, index_size, index_hash) = stored(&mut index, &mut out);
        let mut footer = vec![0u8; 16];
        footer.push(encrypted as u8);
        footer.extend_from_slice(&MAGIC.to_le_bytes());
        footer.extend_from_slice(&11i32.to_le_bytes());
        footer.extend_from_slice(&index_at.to_le_bytes());
        footer.extend_from_slice(&index_size.to_le_bytes());
        footer.extend_from_slice(&index_hash);
        footer.resize(FOOTER as usize, 0);
        out.extend(footer);
        out
    }

    fn listed(bytes: &[u8]) -> Option<PakListResult> {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a_P.pak");
        std::fs::write(&p, bytes).unwrap();
        list(&p, &KEY)
    }

    #[test]
    fn lists_paths_sorted_ignoring_case_with_sizes() {
        for encrypted in [false, true] {
            let r = listed(&pak(&[("Marvel/Content/", "b.uasset", 5), ("Marvel/Content/", "A.uasset", 7), ("Engine/", "c.txt", 1)], encrypted)).unwrap();
            let paths: Vec<_> = r.files.iter().map(|e| e.path.as_str()).collect();
            assert_eq!(paths, ["Engine/c.txt", "Marvel/Content/A.uasset", "Marvel/Content/b.uasset"]);
            assert_eq!((r.total_files, r.total_uncompressed_bytes, r.mount_point.as_str()), (3, 13, "../../../"));
            assert_eq!(r.encrypted_index, encrypted);
        }
    }

    #[test]
    fn a_wrong_key_or_damage_gives_none() {
        let good = pak(&[("Marvel/", "a.uasset", 1)], true);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a_P.pak");
        std::fs::write(&p, &good).unwrap();
        assert!(list(&p, &[8; 32]).is_none());
        // every single flipped byte either lists the same or gives None, and never panics
        let want = listed(&good).unwrap().files.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x5A;
            if let Some(r) = listed(&bad) {
                assert_eq!(r.files.iter().map(|e| e.path.clone()).collect::<Vec<_>>(), want, "byte {i}");
            }
        }
        // cut short anywhere
        for n in [0, 10, 220, good.len() - 1] {
            assert!(listed(&good[..n]).is_none());
        }
    }

    #[test]
    fn names_equal_but_for_case_or_not_ascii_give_none() {
        assert!(listed(&pak(&[("M/", "a.uasset", 1), ("M/", "A.uasset", 1)], false)).is_none());
        assert!(listed(&pak(&[("M/", "é.uasset", 1)], false)).is_none());
    }

    #[test]
    fn unpacks_stored_encrypted_and_zlib_files_and_refuses_what_is_cut_short_or_unknown() {
        use std::io::Write;
        let raw: Vec<u8> = (0..150_000u32).map(|i| (i / 7) as u8).collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let methods = vec!["Zlib".to_string(), "LZ4".to_string()];
        let get = |data: &[u8], p: &Place, name: &str| {
            std::fs::write(&path, data).unwrap();
            bytes(&mut File::open(&path).unwrap(), data.len() as u64, p, name, &KEY, &methods)
        };
        let place = |stored: usize, size: usize| Place { at: 0, stored: stored as u64, size: size as u64, encrypted: false, method: None, block: 0, blocks: vec![] };
        assert_eq!(get(&raw, &place(raw.len(), raw.len()), "a"), Some(raw.clone()));
        assert_eq!(get(&raw, &place(raw.len() + 1, raw.len() + 1), "a"), None, "runs past the end");

        let name = rooted("../../../", "Marvel/Content/A.uasset");
        assert_eq!(name, "Marvel/Content/A.uasset");
        let n = encrypted_len(&name);
        assert!(n.is_multiple_of(64) && (256..=4096).contains(&n), "{n}");
        let mut locked = raw.clone();
        let mut head = locked[..n].to_vec();
        encrypt(&KEY, &mut head);
        locked[..n].copy_from_slice(&head);
        let p = Place { encrypted: true, ..place(raw.len(), raw.len()) };
        locked.resize(raw.len().next_multiple_of(16), 0);
        assert_eq!(get(&locked, &p, &name), Some(raw.clone()));

        let (mut stored, mut blocks) = (Vec::new(), Vec::new());
        for b in raw.chunks(65536) {
            let from = stored.len() as u64;
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(b).unwrap();
            stored.extend(z.finish().unwrap());
            blocks.push((from, stored.len() as u64));
        }
        let zlib = |method, blocks: &[(u64, u64)]| Place { method: Some(method), blocks: blocks.to_vec(), ..place(stored.len(), raw.len()) };
        assert_eq!(get(&stored, &zlib(0, &blocks), "a"), Some(raw.clone()));
        assert_eq!(get(&stored, &zlib(1, &blocks), "a"), None, "a method not read here");
        assert_eq!(get(&stored, &zlib(0, &blocks[..2]), "a"), None, "a block short");
        let huge = Place { size: 1 << 40, block: 16 << 20, ..zlib(0, &vec![(0, 1); 1 << 16]) };
        assert_eq!(get(&stored, &huge, "a"), None, "a size no mod has, before any memory is asked for");
    }

    /// Every .pak of a mods folder unpacked here and by UAssetTool: the same files, byte for byte.
    #[test]
    #[ignore = "reads a mods folder (RX_LIBRARY), and UAssetTool"]
    fn a_librarys_paks_unpack_as_uassettool_unpacks_them() {
        let key = crate::xtra_iostore_read::aes_key();
        let (mut here, mut asked, mut files) = (0, 0, 0);
        let read = |d: &Path| -> std::collections::BTreeMap<String, Vec<u8>> {
            walkdir::WalkDir::new(d).into_iter().flatten().filter(|e| e.file_type().is_file())
                .map(|e| (e.path().strip_prefix(d).unwrap().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect()
        };
        for e in walkdir::WalkDir::new(std::env::var("RX_LIBRARY").unwrap()).into_iter().flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "pak" || x == "pak_disabled" || x == "bak_repak") || p.metadata().unwrap().len() > 300 << 20 {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let (a, b) = (dir.path().join("a"), dir.path().join("b"));
            let Some(n) = unpack(p, &key, &a) else {
                asked += 1;
                println!("asked: {}", p.display());
                continue;
            };
            let tool = uasset_toolkit::extract_pak_all(p.to_str().unwrap(), b.to_str().unwrap(), Some(crate::install_mod::AES_KEY_HEX)).unwrap();
            assert_eq!(n, tool, "{}", p.display());
            assert!(read(&a) == read(&b), "{}", p.display());
            here += 1;
            files += n;
        }
        println!("{here} unpacked here, {asked} asked, {files} files");
        assert!(here >= 100 && files >= 500, "too little to prove anything");
    }

    #[test]
    fn files_that_share_one_block_table_are_not_listed() {
        // sizes safe, the first compression method, 100 blocks
        let mut entry = (7u32 << 29 | 1 << 23 | 100 << 6).to_le_bytes().to_vec();
        [0u32, 400, 400].iter().chain(&[4u32; 100]).for_each(|n| entry.extend_from_slice(&n.to_le_bytes()));
        let of = |names: &[&str]| listed(&pak_of(&entry, &[("M/".to_string(), names.iter().map(|n| (n.to_string(), 0)).collect())], false));
        assert_eq!(of(&["a.uasset"]).unwrap().files.len(), 1);
        assert!(of(&["a.uasset", "b.uasset"]).is_none(), "each would take the whole table's memory again");
    }

    #[test]
    fn a_long_folder_name_is_not_repeated_without_end() {
        let dir = format!("{}/", "a".repeat(1 << 20));
        let of = |n: usize| {
            let names: Vec<_> = (0..n).map(|i| format!("{i}.txt")).collect();
            let files: Vec<_> = names.iter().map(|name| (dir.as_str(), name.as_str(), 1)).collect();
            listed(&pak(&files, false)).map(|r| r.files.len())
        };
        assert_eq!((of(3), of(64)), (Some(3), None));
    }

    #[test]
    fn huge_sizes_never_allocate() {
        let mut b = pak(&[("M/", "a.uasset", 1)], false);
        let n = b.len();
        let footer = n - FOOTER as usize;
        b[footer + 33..footer + 41].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(listed(&b).is_none());
    }
}
