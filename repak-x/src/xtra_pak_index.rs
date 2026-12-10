//! repakxtra: lists a .pak (version 11, the game's and its mods') without UAssetTool, with the same answer as its list_pak:
//! paths from the full directory index, sizes and flags from the encoded entries, sorted as it sorts them. None whenever
//! anything is not what this checks for (another version, a hash that does not match, a name it would sort differently),
//! so the caller asks UAssetTool instead.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use aes::cipher::{BlockDecrypt, KeyInit};
use sha1::{Digest, Sha1};
use uasset_toolkit::{PakListEntry, PakListResult};

const MAGIC: u32 = 0x5A6F12E1;
const FOOTER: u64 = 221;
/// No index part a mod's .pak holds comes near this; a damaged size never allocates more.
const MAX_PART: u64 = 64 << 20;
/// The inherit-from-base mark a patch .pak puts on files it does not hold (UAssetTool skips them).
const INHERITED: u32 = 0x8000_0000;

/// What list_pak gives for `pak`, or None to ask UAssetTool.
pub(crate) fn list(pak: &Path, key: &[u8; 32]) -> Option<PakListResult> {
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
    parse(&mut f, &index, len, encrypted_index, key, version, pak)
}

fn parse(f: &mut File, b: &[u8], len: u64, encrypted: bool, key: &[u8; 32], version: i32, pak: &Path) -> Option<PakListResult> {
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
    let mut files: Vec<(String, PakListEntry)> = Vec::new();
    let dirs = d.u32()?;
    for _ in 0..dirs {
        let dir = d.string()?;
        let count = d.u32()?;
        for _ in 0..count {
            let name = d.string()?;
            let offset = d.u32()?;
            if offset & INHERITED != 0 {
                continue;
            }
            let path = format!("{dir}{name}");
            let entry = encoded_entry(encoded, offset as usize, path.clone())?;
            files.push((path, entry));
        }
    }
    // a later entry of the same path replaces the earlier one, as in UAssetTool's map
    let mut seen = std::collections::HashMap::new();
    for (i, (p, _)) in files.iter().enumerate() {
        seen.insert(p.clone(), i);
    }
    let mut files: Vec<PakListEntry> =
        files.into_iter().enumerate().filter(|(i, (p, _))| seen.get(p) == Some(i)).map(|(_, (_, e))| e).collect();
    // UAssetTool sorts ordinal ignoring case; only plain ASCII names with no two equal but for case sort the same here
    if files.iter().any(|e| !e.path.is_ascii()) {
        return None;
    }
    files.sort_by(|a, b| a.path.to_ascii_uppercase().cmp(&b.path.to_ascii_uppercase()));
    if files.windows(2).any(|w| w[0].path.eq_ignore_ascii_case(&w[1].path)) {
        return None;
    }
    Some(PakListResult {
        pak_path: pak.to_str()?.to_string(),
        version,
        mount_point,
        encrypted_index: encrypted,
        total_files: files.len(),
        filtered_count: files.len(),
        total_uncompressed_bytes: files.iter().try_fold(0u64, |n, e| n.checked_add(e.size))?,
        total_compressed_bytes: files.iter().try_fold(0u64, |n, e| n.checked_add(e.compressed_size))?,
        files,
    })
}

/// One entry of the encoded entries (repak's read_encoded): only its sizes and flags are kept, but every field is read
/// so an entry UAssetTool would fail on is refused here too.
fn encoded_entry(encoded: &[u8], at: usize, path: String) -> Option<PakListEntry> {
    let mut r = Reader { b: encoded.get(at..)?, o: 0 };
    let bits = r.u32()?;
    let slot = (bits >> 23) & 0x3F;
    let encrypted = bits & (1 << 22) != 0;
    let blocks = (bits >> 6) & 0xFFFF;
    if bits & 0x3F == 0x3F {
        r.u32()?;
    }
    let wide = |r: &mut Reader, safe: bool| if safe { r.u32().map(u64::from) } else { r.u64() };
    let _offset = wide(&mut r, bits & (1 << 31) != 0)?;
    let size = wide(&mut r, bits & (1 << 30) != 0)?;
    let compressed_size = if slot > 0 { wide(&mut r, bits & (1 << 29) != 0)? } else { size };
    if blocks > 0 && !(blocks == 1 && !encrypted) {
        r.bytes(blocks as usize * 4)?;
    }
    Some(PakListEntry { path, size, compressed_size, encrypted, compressed: slot > 0 })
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
    if at.checked_add(size)? > len || size > MAX_PART {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0u8; size as usize];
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
    /// A UTF-8 string ending in its NUL. UAssetTool reads no bytes for a length of 0 or less, and a wide (negative)
    /// one is not what a mod writes, so both are refused.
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
mod tests {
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
    fn pak(files: &[(&str, &str, u32)], encrypted: bool) -> Vec<u8> {
        let mut out = vec![0u8; 64]; // stand-in data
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
        let mut fdi = (fdi_dirs.len() as u32).to_le_bytes().to_vec();
        for (dir, names) in &fdi_dirs {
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
        index.extend_from_slice(&(files.len() as u32).to_le_bytes());
        index.extend_from_slice(&0u64.to_le_bytes());
        for (at, size, hash) in [(phi_at, phi_size, phi_hash), (fdi_at, fdi_size, fdi_hash)] {
            index.extend_from_slice(&1u32.to_le_bytes());
            index.extend_from_slice(&at.to_le_bytes());
            index.extend_from_slice(&size.to_le_bytes());
            index.extend_from_slice(&hash);
        }
        index.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        index.extend_from_slice(&encoded);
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
    fn huge_sizes_never_allocate() {
        let mut b = pak(&[("M/", "a.uasset", 1)], false);
        let n = b.len();
        let footer = n - FOOTER as usize;
        b[footer + 33..footer + 41].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(listed(&b).is_none());
    }
}
