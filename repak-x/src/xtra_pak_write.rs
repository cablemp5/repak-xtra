//! repakxtra: writes a version 11 .pak as UAssetTool does: files uncompressed, the start of each and the whole index encrypted.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use aes::cipher::{BlockEncrypt, KeyInit};
use sha1::{Digest, Sha1};

type Res<T> = Result<T, String>;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;
/// what the game's own .pak files hold between the index and the footer
const MARK: [u8; 35] = [0x06, 0x12, 0x24, 0x20, 0x06, 0, 0, 0, 1, 2, 0, 0x10, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0];

/// A file as written: its path in the .pak and the hash of its bytes.
pub(crate) type Written = (String, [u8; 20]);

struct Seal(aes::Aes256);

impl Seal {
    fn new(key: &[u8; 32]) -> Seal {
        let mut k = *key;
        k.chunks_exact_mut(4).for_each(<[u8]>::reverse);
        Seal(aes::Aes256::new(&k.into()))
    }

    fn encrypt(&self, whole_blocks: &mut [u8]) {
        for b in whole_blocks.chunks_exact_mut(16) {
            b.chunks_exact_mut(4).for_each(<[u8]>::reverse);
            self.0.encrypt_block(aes::Block::from_mut_slice(b));
            b.chunks_exact_mut(4).for_each(<[u8]>::reverse);
        }
    }

    /// An index part padded and encrypted, with the hash of what was padded.
    fn part(&self, mut d: Vec<u8>) -> (Vec<u8>, [u8; 20]) {
        d.resize(d.len().next_multiple_of(16), 0);
        let hash = Sha1::digest(&d).into();
        self.encrypt(&mut d);
        (d, hash)
    }
}

fn string(out: &mut Vec<u8>, s: &str) -> Res<()> {
    out.extend(i32::try_from(s.len() + 1).map_err(|_| "a path too long")?.to_le_bytes());
    out.extend(s.as_bytes());
    out.push(0);
    Ok(())
}

fn count(n: usize) -> Res<[u8; 4]> {
    u32::try_from(n).map(u32::to_le_bytes).map_err(|_| "a .pak index too large".into())
}

/// Writes `files` in their order, one held at a time. Refuses a path the index cannot spell or one written twice.
pub(crate) fn write<'a>(out: &mut impl Write, mount: &str, seed: u64, key: &[u8; 32], files: impl IntoIterator<Item = Res<(String, Cow<'a, [u8]>)>>) -> Res<Vec<Written>> {
    let failed = |e: std::io::Error| format!("Could not write the .pak ({e})");
    if !mount.is_ascii() {
        return Err("a mount point that is not ASCII".into());
    }
    let seal = Seal::new(key);
    let (mut at, mut written, mut encoded, mut hashes) = (0u64, Vec::new(), Vec::new(), Vec::new());
    let mut dirs: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    for f in files {
        let (path, data) = f?;
        if !crate::xtra_extract::safe_entry(&path) || !path.is_ascii() || path.starts_with('/') || path.contains('\\') {
            return Err(format!("{path} is not a path a .pak can hold"));
        }
        if !seen.insert(path.to_ascii_lowercase()) {
            return Err(format!("{path} is in it twice"));
        }
        let entry = u32::try_from(encoded.len()).map_err(|_| "a .pak index too large")?;
        let size = data.len() as u64;
        let hash: [u8; 20] = Sha1::digest(&data).into();
        let mut head = Vec::with_capacity(53);
        head.extend(0u64.to_le_bytes());
        head.extend(size.next_multiple_of(16).to_le_bytes());
        head.extend(size.to_le_bytes());
        head.extend(0u32.to_le_bytes());
        head.extend(hash);
        head.push(1);
        head.extend(0u32.to_le_bytes());
        out.write_all(&head).map_err(failed)?;
        let sealed = crate::xtra_pak_index::encrypted_len(&crate::xtra_pak_index::rooted(mount, &path)).min(data.len().next_multiple_of(16));
        let mut start = data[..sealed.min(data.len())].to_vec();
        start.resize(sealed, 0);
        seal.encrypt(&mut start);
        out.write_all(&start).map_err(failed)?;
        if let Some(rest) = data.get(sealed..) {
            out.write_all(rest).map_err(failed)?;
            out.write_all(&[0; 16][..rest.len().next_multiple_of(16) - rest.len()]).map_err(failed)?;
        }
        // encrypted, then whether the stored size, the size, and the offset fit 32 bits
        let fits = |v: u64| u32::try_from(v).is_ok();
        let flag = |on: bool, bit: u32| u32::from(on) << bit;
        encoded.extend((1 << 22 | flag(fits(size.next_multiple_of(16)), 29) | flag(fits(size), 30) | flag(fits(at), 31)).to_le_bytes());
        for v in [at, size] {
            encoded.extend(&v.to_le_bytes()[..if fits(v) { 4 } else { 8 }]);
        }
        let mut h = FNV_OFFSET.wrapping_add(seed);
        path.to_ascii_lowercase().encode_utf16().flat_map(u16::to_le_bytes).for_each(|b| h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME));
        hashes.extend(h.to_le_bytes());
        hashes.extend(entry.to_le_bytes());
        // every folder above the file is listed, the root as "/"
        let (dir, name) = path.rsplit_once('/').map_or(("/".to_string(), path.as_str()), |(d, n)| (format!("{d}/"), n));
        let mut above = String::new();
        for part in path.split_inclusive('/').filter(|p| p.ends_with('/')) {
            above.push_str(part);
            dirs.entry(above.clone()).or_default();
        }
        dirs.entry("/".into()).or_default();
        dirs.entry(dir).or_default().insert(name.to_string(), entry);
        at += 53 + size.next_multiple_of(16);
        written.push((path, hash));
    }
    let mut phi = count(written.len())?.to_vec();
    phi.extend(hashes);
    phi.extend([0; 4]);
    let mut fdi = count(dirs.len())?.to_vec();
    for (dir, names) in &dirs {
        string(&mut fdi, dir)?;
        fdi.extend(count(names.len())?);
        for (name, entry) in names {
            string(&mut fdi, name)?;
            fdi.extend(entry.to_le_bytes());
        }
    }
    let (phi, fdi) = (seal.part(phi), seal.part(fdi));
    let mut index = Vec::new();
    string(&mut index, mount)?;
    index.extend(count(written.len())?);
    index.extend(seed.to_le_bytes());
    // the two parts follow the index: its length so far, their two records, the entries, and the count of files left out
    let phi_at = at + (index.len() + 2 * 40 + 4 + encoded.len() + 4).next_multiple_of(16) as u64;
    for (at, (part, hash)) in [(phi_at, &phi), (phi_at + phi.0.len() as u64, &fdi)] {
        index.extend(1u32.to_le_bytes());
        index.extend(at.to_le_bytes());
        index.extend((part.len() as u64).to_le_bytes());
        index.extend(hash);
    }
    index.extend(count(encoded.len())?);
    index.extend(encoded);
    index.extend([0; 4]);
    let (index, hash) = seal.part(index);
    let mut foot = MARK.to_vec();
    foot.extend([0; 16]);
    foot.push(1);
    foot.extend(0x5A6F_12E1u32.to_le_bytes());
    foot.extend(11u32.to_le_bytes());
    foot.extend(at.to_le_bytes());
    foot.extend((index.len() as u64).to_le_bytes());
    foot.extend(hash);
    foot.extend([0; 160]);
    for part in [&index, &phi.0, &fdi.0, &foot] {
        out.write_all(part).map_err(failed)?;
    }
    Ok(written)
}

/// Writes the .pak at `to` and reads every file of it back, taking a wrong one away again.
pub(crate) fn save<'a>(to: &Path, mount: &str, seed: u64, files: impl IntoIterator<Item = Res<(String, Cow<'a, [u8]>)>>) -> Res<usize> {
    let key = crate::xtra_iostore_read::aes_key();
    let done = (|| {
        let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(to).map_err(|e| format!("Could not write the .pak ({e})"))?);
        let written = write(&mut out, mount, seed, &key, files)?;
        out.into_inner().map_err(|e| format!("Could not write the .pak ({e})"))?;
        check(to, mount, &key, &written)?;
        Ok(written.len())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(to);
    }
    done
}

/// The .pak holds exactly these files, under this mount point.
fn check(pak: &Path, mount: &str, key: &[u8; 32], written: &[Written]) -> Res<()> {
    let want: std::collections::HashMap<&str, &[u8; 20]> = written.iter().map(|(p, h)| (p.as_str(), h)).collect();
    let same = |path: &str, data: Vec<u8>| Some(want.get(path).is_some_and(|h| Sha1::digest(&data).as_slice() == *h));
    let (listed, same) = crate::xtra_pak_index::each(pak, key, same).ok_or("the written .pak does not read back")?;
    let whole = listed.mount_point == mount && same.len() == written.len() && same.iter().all(|s| *s);
    whole.then_some(()).ok_or_else(|| "the written .pak does not read back the same".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_pak_reads_back_with_every_file_and_folder() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.pak");
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("Marvel/Content/WwiseAudio/1.bnk", (0..70_000u32).map(|i| (i % 251) as u8).collect()),
            ("Marvel/Config/Default.ini", b"[a]".to_vec()),
            ("root.txt", Vec::new()),
            ("Marvel/Content/WwiseAudio/16.bnk", vec![7; 16]),
        ];
        let give = || files.iter().map(|(p, d)| Ok((p.to_string(), Cow::Borrowed(&d[..]))));
        assert_eq!(save(&to, "../../../", 5, give()).unwrap(), 4);
        let key = crate::xtra_iostore_read::aes_key();
        let (listed, back) = crate::xtra_pak_index::each(&to, &key, |p, d| Some((p.to_string(), d))).unwrap();
        assert_eq!((listed.total_files, listed.total_uncompressed_bytes), (4, 70_019));
        for (p, d) in &files {
            assert!(back.contains(&(p.to_string(), d.clone())), "{p}");
        }
        let out = dir.path().join("out");
        assert_eq!(crate::xtra_pak_index::unpack(&to, &key, &out), Some(4));
        assert_eq!(std::fs::read(out.join("Marvel/Config/Default.ini")).unwrap(), b"[a]");
        let one = |path: &str| crate::xtra_pak_index::file(&to, &key, path);
        assert_eq!((one("Marvel/Config/Default.ini"), one("/root.txt"), one("Marvel/config/Default.ini"), one("Marvel/Config")), (Some(b"[a]".to_vec()), Some(Vec::new()), None, None));
        // a .pak made anew at the same place is listed anew
        save(&to, "../../../", 5, give().skip(1).chain([Ok(("Marvel/Config/New.ini".to_string(), Cow::Borrowed(&b"[b]"[..])))])).unwrap();
        assert_eq!((one("Marvel/Config/New.ini"), one(files[0].0)), (Some(b"[b]".to_vec()), None));
        for bad in ["../up.txt", "a//b", "C:/x", "A/caf\u{e9}.txt", "marvel/config/default.ini"] {
            let two = give().chain([Ok((bad.to_string(), Cow::Borrowed(&b"x"[..])))]);
            assert!(save(&to, "../../../", 0, two).is_err(), "{bad}");
            assert!(!to.exists(), "a refused .pak is not left behind");
        }
    }

    /// REPAKXTRA_PAK_FILES is a folder: packed by the tool and here. The files come out byte for byte the same, listed in another order.
    #[test]
    #[ignore = "needs a folder and the tool"]
    fn a_pak_holds_the_tools_bytes() {
        let Some(from) = std::env::var_os("REPAKXTRA_PAK_FILES").map(std::path::PathBuf::from) else { return };
        let mut files: Vec<(String, String)> = walkdir::WalkDir::new(&from).into_iter().flatten().filter(|e| e.file_type().is_file())
            .map(|e| (e.path().strip_prefix(&from).unwrap().to_string_lossy().replace('\\', "/"), e.path().to_string_lossy().into_owned())).collect();
        files.sort();
        let dir = tempfile::tempdir().unwrap();
        let (theirs, ours) = (dir.path().join("t.pak"), dir.path().join("o.pak"));
        uasset_toolkit::create_pak(theirs.to_str().unwrap(), files.clone(), Some("../../../"), Some(0), Some(crate::install_mod::AES_KEY_HEX)).unwrap();
        save(&ours, "../../../", 0, files.iter().map(|(rel, abs)| Ok((rel.clone(), Cow::Owned(std::fs::read(abs).unwrap()))))).unwrap();
        let key = crate::xtra_iostore_read::aes_key();
        let inside = |pak: &Path| {
            let mut files = crate::xtra_pak_index::each(pak, &key, |p, d| Some((p.to_string(), d))).unwrap().1;
            files.sort();
            files
        };
        assert!(inside(&theirs) == inside(&ours));
        let (a, b) = (std::fs::read(&theirs).unwrap(), std::fs::read(&ours).unwrap());
        // the footer is 221 bytes and tells where the list starts
        let list = |b: &[u8]| u64::from_le_bytes(b[b.len() - 221 + 25..][..8].try_into().unwrap()) as usize;
        assert_eq!((a.len(), list(&a)), (b.len(), list(&b)));
        assert!(a[..list(&a)] == b[..list(&b)]);
        eprintln!("{} files, {} bytes, the same up to the list at {}", files.len(), a.len(), list(&a));
    }
}
