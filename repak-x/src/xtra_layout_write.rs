//! A relayout rewrite of a cooked 5.3 package, byte for byte as UAssetTool's JSON write gives it, and a decline for anything not proven equal.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

const MAGIC: u32 = 0x9E2A_83C1;
/// a cooked 5.3 export map entry
pub(crate) const EXPORT: usize = 96;
/// a cooked import map entry: class package, class name, outer, object name, optional
pub(crate) const IMPORT: usize = 32;

type Res<T> = Result<T, String>;

pub(crate) fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn get<const N: usize>(b: &[u8], o: usize) -> Res<[u8; N]> {
    b.get(o..o + N).and_then(|s| s.try_into().ok()).ok_or_else(|| "truncated".into())
}
pub(crate) fn i32_at(b: &[u8], o: usize) -> Res<i32> { get::<4>(b, o).map(i32::from_le_bytes) }
pub(crate) fn u32_at(b: &[u8], o: usize) -> Res<u32> { get::<4>(b, o).map(u32::from_le_bytes) }
pub(crate) fn i64_at(b: &[u8], o: usize) -> Res<i64> { get::<8>(b, o).map(i64::from_le_bytes) }

#[allow(clippy::cast_possible_truncation)] // i < 256
const fn tables() -> ([u32; 256], [u32; 256]) {
    let (mut msb, mut lsb) = ([0u32; 256], [0u32; 256]);
    let mut i = 0;
    while i < 256 {
        let (mut a, mut b) = ((i as u32) << 24, i as u32);
        let mut k = 0;
        while k < 8 {
            a = if a & 0x8000_0000 != 0 { (a << 1) ^ 0x04C1_1DB7 } else { a << 1 };
            b = if b & 1 != 0 { (b >> 1) ^ 0xEDB8_8320 } else { b >> 1 };
            k += 1;
        }
        msb[i] = a;
        lsb[i] = b;
        i += 1;
    }
    (msb, lsb)
}
const CRC: ([u32; 256], [u32; 256]) = tables();

/// UAssetAPI's CRCGenerator.GenerateHash for an ASCII name: Strihash_DEPRECATED low, StrCrc32 high.
fn name_hash(s: &str) -> u32 {
    let (dep, sb8) = (&CRC.0, &CRC.1);
    let mut h = 0u32;
    for c in s.bytes() {
        let c = c.to_ascii_uppercase();
        h = ((h >> 8) & 0x00FF_FFFF) ^ dep[((h ^ c as u32) & 0xFF) as usize];
    }
    let mut crc = !0u32;
    for c in s.bytes() {
        crc = (crc >> 8) ^ sb8[((crc ^ c as u32) & 0xFF) as usize];
        for _ in 0..3 {
            crc = (crc >> 8) ^ sb8[(crc & 0xFF) as usize];
        }
    }
    (h & 0xFFFF) | ((!crc & 0xFFFF) << 16)
}

/// FName.FromStringFragments: the base and number the tool writes a name as, None when it keeps the name whole.
#[allow(clippy::string_slice, clippy::cast_sign_loss)] // i sits on an ASCII byte of n, and the number parsed from digits is not negative
pub(crate) fn split(n: &str) -> Option<(&str, u32)> {
    let b = n.as_bytes();
    if !b.last()?.is_ascii_digit() {
        return None;
    }
    let mut i = b.len() - 1;
    while i > 1 && b[i].is_ascii_digit() {
        i -= 1;
    }
    let end = &n[i + 1..];
    if b[i] != b'_' || !(end.len() == 1 || !end.starts_with('0')) {
        return None;
    }
    // the stored number is the suffix plus one, which must still fit an int32
    let v: i32 = end.parse().ok().filter(|v| *v < i32::MAX)?;
    Some((&n[..i], v as u32 + 1))
}

pub(crate) fn fstring(b: &[u8], o: usize) -> Res<(String, usize)> {
    let n = i32_at(b, o)?;
    // a negative length is a UTF-16 name, as the cook writes any name that is not plain ASCII
    if (-1024..0).contains(&n) {
        let s = b.get(o + 4..o + 4 + 2 * n.unsigned_abs() as usize).ok_or("truncated")?;
        let units: Vec<u16> = s.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        ensure(units.last() == Some(&0), "name spelling")?;
        let text = String::from_utf16(&units[..units.len() - 1]).map_err(|_| "name spelling")?;
        ensure(!text.is_ascii() && !text.contains('\0'), "name spelling")?;
        return Ok((text, o + 4 + s.len()));
    }
    ensure(n > 0 && n <= 1024, "name length")?;
    let s = b.get(o + 4..o + 4 + n as usize).ok_or("truncated")?;
    ensure(s[s.len() - 1] == 0 && s[..s.len() - 1].iter().all(|c| (32..128).contains(c)), "name spelling")?;
    Ok((String::from_utf8_lossy(&s[..s.len() - 1]).into_owned(), o + 4 + n as usize))
}

#[allow(clippy::cast_possible_truncation)] // names are read at 1024 bytes or less
fn put_fstring(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as i32 + 1).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

/// The summary fields the rewrite reads or moves, by their offset in the .uasset.
#[derive(Default)]
pub(crate) struct Summary {
    pub(crate) total: usize,
    pub(crate) name_count: usize,
    pub(crate) name_offset: usize,
    /// i32 offsets the tool recomputes: each moves with the name map when it is set
    shifted: Vec<usize>,
    gen_names: Vec<usize>,
    soft_paths: usize,
    gatherable: usize,
    pub(crate) exports: (usize, usize),
    pub(crate) imports: (usize, usize),
    depends: usize,
    soft_packages: (usize, usize),
    searchable: usize,
    thumbnails: usize,
    registry: usize,
    bulk: usize,
    world_tile: usize,
    preload: usize,
    names_referenced: usize,
    payload_toc: usize,
    data_resources: usize,
}

pub(crate) fn summary(b: &[u8]) -> Res<Summary> {
    ensure(u32_at(b, 0)? == MAGIC && i32_at(b, 4)? == -8, "not a 5.x legacy package")?;
    ensure(i32_at(b, 12)? == 0 && i32_at(b, 16)? == 0 && i32_at(b, 24)? == 0, "versioned")?;
    let mut s = Summary { total: 28, ..Default::default() };
    let mut o = 32;
    let n = i32_at(b, o)?;
    ensure((1..=1024).contains(&n), "folder name")?;
    // cooked: editor-only data filtered out and properties unversioned, the only layout read or written here
    ensure(u32_at(b, o + 4 + n as usize)? & 0x8000_2000 == 0x8000_2000, "package flags")?;
    o += 4 + n as usize + 4;
    s.name_count = o;
    s.name_offset = o + 4;
    s.soft_paths = o + 8;
    s.gatherable = o + 16;
    s.exports = (o + 24, o + 28);
    s.imports = (o + 32, o + 36);
    s.depends = o + 40;
    s.soft_packages = (o + 44, o + 48);
    s.searchable = o + 52;
    s.thumbnails = o + 56;
    o += 60 + 16;
    let gens = i32_at(b, o)?;
    ensure((0..=64).contains(&gens), "generations")?;
    s.gen_names = (0..gens as usize).map(|g| o + 4 + 8 * g + 4).collect();
    o += 4 + 8 * gens as usize;
    for _ in 0..2 {
        o += 10;
        let n = i32_at(b, o)?;
        ensure((0..=1024).contains(&n), "engine version")?;
        o += 4 + n as usize;
    }
    o += 4;
    ensure(i32_at(b, o)? == 0, "compressed chunks")?;
    o += 8;
    ensure(i32_at(b, o)? == 0, "additional packages")?;
    o += 4;
    s.registry = o;
    s.bulk = o + 4;
    s.world_tile = o + 12;
    let chunks = i32_at(b, o + 16)?;
    ensure((0..=64).contains(&chunks), "chunk ids")?;
    o += 20 + 4 * chunks as usize;
    s.preload = o + 4;
    s.names_referenced = o + 8;
    s.payload_toc = o + 12;
    s.data_resources = o + 20;
    ensure(o + 24 == i32_at(b, s.name_offset)? as usize, "summary does not end at the name map")?;
    s.shifted = vec![s.soft_paths + 4, s.gatherable + 4, s.exports.1, s.imports.1, s.depends, s.soft_packages.1, s.searchable, s.thumbnails, s.registry, s.world_tile, s.preload, s.data_resources, s.total];
    Ok(s)
}

fn header_len(b: &[u8]) -> Res<usize> {
    let (mut o, mut nz) = (0usize, 0usize);
    loop {
        let h = u16::from_le_bytes(get::<2>(b, o)?);
        o += 2;
        if h & 128 != 0 {
            nz += (h >> 9) as usize;
        }
        if h & 256 != 0 {
            break;
        }
        ensure(o < 8192, "header fragments")?;
    }
    let end = o + mask_len(nz);
    ensure(end <= b.len(), "truncated header")?;
    Ok(end)
}

pub(crate) fn mask_len(nz: usize) -> usize {
    match nz { 0 => 0, 1..=8 => 1, 9..=16 => 2, _ => 4 * nz.div_ceil(32) }
}

/// An unversioned header from the decode's OriginalUnversionedHeader, as UAssetAPI writes it.
#[allow(clippy::cast_possible_truncation)] // fields are checked under 128 first
fn encode_header(h: &Value) -> Res<Vec<u8>> {
    let frags = h.get("Fragments").and_then(Value::as_array).filter(|f| !f.is_empty()).ok_or("no fragments")?;
    let (mut out, mut nz) = (Vec::new(), 0usize);
    for (i, f) in frags.iter().enumerate() {
        let n = |k: &str| f.get(k).and_then(Value::as_u64).ok_or_else(|| format!("fragment {k}"));
        let flag = |k: &str| f.get(k).and_then(Value::as_bool).ok_or_else(|| format!("fragment {k}"));
        let (skip, num, zeroes, last) = (n("SkipNum")?, n("ValueNum")?, flag("bHasAnyZeroes")?, flag("bIsLast")?);
        ensure(skip < 128 && num < 128 && last == (i + 1 == frags.len()), "fragment bounds")?;
        out.extend_from_slice(&((skip | (zeroes as u64) << 7 | (last as u64) << 8 | num << 9) as u16).to_le_bytes());
        if zeroes {
            nz += num as usize;
        }
    }
    let mask: Vec<bool> = h.get("ZeroMask").and_then(Value::as_array).map_or(Ok(Vec::new()), |m| m.iter().map(|b| b.as_bool().ok_or("zero mask")).collect())?;
    ensure(mask.len() == nz, "zero mask length")?;
    let mut bits = vec![0u8; mask_len(nz)];
    for (i, z) in mask.iter().enumerate() {
        if *z {
            bits[i / 8] |= 1 << (i % 8);
        }
    }
    out.extend(bits);
    Ok(out)
}

fn strings<'a>(v: &'a Value, out: &mut HashSet<&'a str>) {
    match v {
        Value::String(s) => {
            out.insert(s);
        }
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(m) => m.iter().filter(|(k, _)| *k != "$type" && *k != "Extras").for_each(|(_, x)| strings(x, out)),
        _ => {}
    }
}

/// The tool's write of `json` (remapped headers, as to_tool_json leaves it) from the package's own bytes, or why it declines.
#[allow(clippy::cast_possible_truncation)] // every count and offset is bounded by the package's bytes, checked as it is read
pub(crate) fn write(ua: &[u8], ue: &[u8], json: &Value) -> Res<(Vec<u8>, Vec<u8>)> {
    let s = summary(ua)?;
    let at = |o: usize| i32_at(ua, o);
    let total = at(s.total)? as usize;
    ensure(total == ua.len(), "header size")?;
    for (o, why) in [(s.gatherable + 4, "gatherable text"), (s.searchable, "searchable names"), (s.thumbnails, "thumbnails"), (s.world_tile, "world tile"), (s.soft_paths, "soft object paths")] {
        ensure(at(o)? == 0, why)?;
    }
    ensure(i64_at(ua, s.payload_toc)? <= 0 && at(s.data_resources)? <= 0, "payload or data resources")?;
    let (nc, no) = (at(s.name_count)?, at(s.name_offset)? as usize);
    ensure((0..=65536).contains(&nc), "name count")?;
    let mut names = Vec::with_capacity(nc as usize);
    let mut o = no;
    for _ in 0..nc {
        let (n, next) = fstring(ua, o)?;
        names.push(n);
        o = next + 4;
    }
    let names_end = o;
    ensure(no <= names_end && names_end <= total, "name map")?;
    // the tables after the name map, in the order the tool writes them, each inside the header
    let off = |o: usize| at(o).and_then(|v| usize::try_from(v).map_err(|_| "negative offset".to_string()));
    let (ec, eo, ic, io, depends) = (off(s.exports.0)?, off(s.exports.1)?, off(s.imports.0)?, off(s.imports.1)?, off(s.depends)?);
    let (sc, so) = (off(s.soft_packages.0)?, off(s.soft_packages.1)?);
    let span = |count: usize, size: usize, from: usize| count.checked_mul(size).and_then(|n| n.checked_add(from));
    ensure(names_end <= io && span(ic, IMPORT, io) == Some(eo) && span(ec, EXPORT, eo) == Some(depends) && depends <= total, "import and export maps")?;
    ensure(sc == 0 || so >= names_end && span(sc, 8, so).is_some_and(|e| e <= total), "soft package references")?;
    let (registry, preload) = (i64::from(at(s.registry)?), i64::from(at(s.preload)?));
    ensure(registry <= 0 || preload >= registry && preload - registry < 8, "asset registry data")?;
    let all: Vec<String> = json.get("NameMap").and_then(Value::as_array).ok_or("no name map")?.iter().map(|n| n.as_str().map(String::from).ok_or("name map")).collect::<Result<_, _>>()?;
    ensure(all.len() >= names.len() && all[..names.len()] == names[..] && all.iter().all(|n| n.is_ascii()), "name map is not the package's")?;
    let place: HashMap<&str, u32> = all.iter().enumerate().map(|(i, n)| (n.as_str(), i as u32)).collect();
    ensure(place.len() == all.len() && !place.contains_key(""), "duplicate or empty name")?;
    let mut moves: HashMap<u32, (u32, u32)> = HashMap::new();
    for (i, n) in names.iter().enumerate() {
        if let Some((base, num)) = split(n) {
            moves.insert(i as u32, (*place.get(base).ok_or("base not listed")?, num));
        }
    }
    let exports = json.get("Exports").and_then(Value::as_array).ok_or("no exports")?;
    // the tool spells such names as a base and a number in decoded export data too, which this does not walk
    let mut held = HashSet::new();
    exports.iter().filter_map(|e| e.get("Data")).for_each(|d| strings(d, &mut held));
    ensure(!moves.keys().any(|i| held.contains(names[*i as usize].as_str())), "a numbered name in export data")?;

    let mut out = ua[..no].to_vec();
    for n in &all {
        put_fstring(&mut out, n);
        out.extend_from_slice(&name_hash(n).to_le_bytes());
    }
    let d = out.len() as i64 - names_end as i64;
    ensure(d >= 0, "name map shrank")?;
    let shift = |o: usize| o + d as usize;
    out.extend_from_slice(&ua[names_end..]);
    let set = |out: &mut Vec<u8>, o: usize, v: i32| out[o..o + 4].copy_from_slice(&v.to_le_bytes());
    let count = all.len() as i32;
    set(&mut out, s.name_count, count);
    s.gen_names.iter().for_each(|g| set(&mut out, *g, count));
    set(&mut out, s.names_referenced, at(s.names_referenced)?.max(count));
    for f in &s.shifted {
        let v = at(*f)?;
        if v > 0 {
            set(&mut out, *f, i32::try_from(v as i64 + d).map_err(|_| "offset")?);
        }
    }
    ensure(ec > 0 && ec == exports.len(), "export count")?;

    // export data, in export map order as the tool writes it, each header replaced
    let (mut body, mut pos, mut next) = (Vec::with_capacity(ue.len() + 64), total as i64 + d, total as i64);
    for (k, e) in exports.iter().enumerate() {
        let entry = eo + EXPORT * k;
        let (size, off) = (i64_at(ua, entry + 28)?, i64_at(ua, entry + 36)?);
        ensure(off == next && size > 0, "export data out of order")?;
        next = next.checked_add(size).ok_or("export size")?;
        let x = ue.get((off - total as i64) as usize..(off - total as i64 + size) as usize).ok_or("export data")?;
        let raw = e.get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport");
        let start = body.len();
        match e.get("OriginalUnversionedHeader").filter(|h| h.is_object()) {
            _ if raw => body.extend_from_slice(x),
            Some(h) => {
                body.extend(encode_header(h)?);
                body.extend_from_slice(&x[header_len(x)?..]);
            }
            None => return Err("an export without its header".into()),
        }
        let new = (body.len() - start) as i64;
        let o = shift(entry);
        out[o + 28..o + 36].copy_from_slice(&new.to_le_bytes());
        out[o + 36..o + 44].copy_from_slice(&pos.to_le_bytes());
        pos += new;
    }
    ensure(ue.get((next - total as i64) as usize..) == Some(&MAGIC.to_le_bytes()[..]), "export data does not end the file")?;
    ensure(i64_at(ua, s.bulk)? == next, "bulk data start")?;
    out[s.bulk..s.bulk + 8].copy_from_slice(&pos.to_le_bytes());
    body.extend_from_slice(&MAGIC.to_le_bytes());

    let respell = |out: &mut Vec<u8>, at: usize| -> Res<()> {
        let (i, num) = (u32_at(out, at)?, u32_at(out, at + 4)?);
        ensure(i64::from(i) < i64::from(nc), "name index")?;
        if let (0, Some((base, n))) = (num, moves.get(&i)) {
            out[at..at + 4].copy_from_slice(&base.to_le_bytes());
            out[at + 4..at + 8].copy_from_slice(&n.to_le_bytes());
        }
        Ok(())
    };
    for k in 0..ic {
        for f in [0, 8, 20] {
            respell(&mut out, shift(io + IMPORT * k + f))?;
        }
    }
    for k in 0..ec {
        respell(&mut out, shift(eo + EXPORT * k + 16))?;
    }
    for k in 0..sc {
        respell(&mut out, shift(so + 8 * k))?;
    }
    Ok((out, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_hash_matches_the_tool() {
        // from a package the tool wrote: AOIntensity's hash bytes e5 22 71 11
        assert_eq!(name_hash("AOIntensity"), 0x1171_22e5);
    }

    #[test]
    fn names_read_in_both_spellings_the_cook_writes() {
        let mut b = 4i32.to_le_bytes().to_vec();
        b.extend(b"Abc\0");
        let wide: Vec<u16> = "Héros\0".encode_utf16().collect();
        b.extend((-(wide.len() as i32)).to_le_bytes());
        b.extend(wide.iter().flat_map(|u| u.to_le_bytes()));
        let (a, next) = fstring(&b, 0).unwrap();
        assert_eq!((a.as_str(), next), ("Abc", 8));
        assert_eq!(fstring(&b, next).unwrap(), ("Héros".to_string(), b.len()));
        // a wide name with no terminator, and a plain ASCII one spelled wide, are not the cook's
        let mut bad = (-2i32).to_le_bytes().to_vec();
        bad.extend([0x41, 0, 0x42, 0]);
        assert!(fstring(&bad, 0).is_err());
        let mut ascii = (-2i32).to_le_bytes().to_vec();
        ascii.extend([0x41, 0, 0, 0]);
        assert!(fstring(&ascii, 0).is_err());
        assert!(fstring(&(-1i32).to_le_bytes(), 0).is_err());
    }

    #[test]
    fn split_follows_fname_from_string() {
        assert_eq!(split("MI_Black_13"), Some(("MI_Black", 14)));
        assert_eq!(split("Step_0"), Some(("Step", 1)));
        assert_eq!(split("UV_01"), None);
        assert_eq!(split("Step1"), None);
        assert_eq!(split("_5"), None);
        assert_eq!(split("A_99999999999"), None);
        assert_eq!(split("A_2147483647"), None);
        assert_eq!(split("A_2147483646"), Some(("A", 2_147_483_647)));
    }

    #[test]
    fn header_round_trips() {
        let h = serde_json::json!({ "Fragments": [
            { "SkipNum": 10, "ValueNum": 1, "bHasAnyZeroes": false, "bIsLast": false },
            { "SkipNum": 5, "ValueNum": 9, "bHasAnyZeroes": true, "bIsLast": true } ],
            "ZeroMask": [false, true, false, false, false, false, false, false, true] });
        let b = encode_header(&h).unwrap();
        assert_eq!(b[..4], [0x0a, 0x02, 0x85, 0x13]);
        assert_eq!(b[4..], [0x02, 0x01]);
        assert_eq!(header_len(&b).unwrap(), b.len());
        assert!(header_len(&[0x80, 0x03]).is_err());
    }

    fn put(b: &mut [u8], o: usize, v: &[u8]) { b[o..o + v.len()].copy_from_slice(v); }

    // the smallest package write() takes: one name, no imports, one export of a two byte header and four bytes of data
    fn tiny() -> (Vec<u8>, Vec<u8>, Value) {
        let mut ua = vec![0u8; 315];
        put(&mut ua, 0, &MAGIC.to_le_bytes());
        put(&mut ua, 4, &(-8i32).to_le_bytes());
        put(&mut ua, 28, &315i32.to_le_bytes());
        put(&mut ua, 32, &1i32.to_le_bytes());
        put(&mut ua, 37, &0x8000_2000u32.to_le_bytes());
        for (o, v) in [(41, 1i32), (45, 209), (65, 1), (69, 219), (77, 219), (81, 315), (193, 1)] {
            put(&mut ua, o, &v.to_le_bytes());
        }
        put(&mut ua, 169, &321i64.to_le_bytes());
        put(&mut ua, 209, &2i32.to_le_bytes());
        put(&mut ua, 213, b"A\0");
        put(&mut ua, 215, &name_hash("A").to_le_bytes());
        put(&mut ua, 219 + 28, &6i64.to_le_bytes());
        put(&mut ua, 219 + 36, &315i64.to_le_bytes());
        let ue = [&[0x00, 0x03, 1, 2, 3, 4][..], &MAGIC.to_le_bytes()].concat();
        let json = serde_json::json!({ "NameMap": ["A"], "Exports": [{ "$type": "NormalExport", "OriginalUnversionedHeader": {
            "Fragments": [{ "SkipNum": 0, "ValueNum": 1, "bHasAnyZeroes": false, "bIsLast": true }], "ZeroMask": [] } }] });
        (ua, ue, json)
    }

    #[test]
    fn an_unchanged_package_writes_back_as_it_was() {
        let (ua, ue, json) = tiny();
        assert_eq!(write(&ua, &ue, &json).unwrap(), (ua, ue));
    }

    #[test]
    fn malformed_packages_decline() {
        let (ua, ue, json) = tiny();
        let bad = |o: usize, v: &[u8]| {
            let mut b = ua.clone();
            put(&mut b, o, v);
            write(&b, &ue, &json).unwrap_err()
        };
        assert_eq!(bad(165, &[5, 0, 0, 0]), "asset registry data");
        assert_eq!(bad(37, &0x2000u32.to_le_bytes()), "package flags");
        assert_eq!(bad(37, &0x8000_0000u32.to_le_bytes()), "package flags");
        assert_eq!(bad(81, &100i32.to_le_bytes()), "import and export maps");
        assert_eq!(bad(77, &211i32.to_le_bytes()), "import and export maps");
        assert_eq!(bad(69, &(-1i32).to_le_bytes()), "negative offset");
        assert_eq!(bad(85, &[1, 0, 0, 0]), "soft package references");
        assert_eq!(bad(219 + 16, &[0xff; 4]), "name index");
        let truncated = [&[0x80, 0x03][..], &MAGIC.to_le_bytes()].concat();
        let mut b = ua.clone();
        put(&mut b, 219 + 28, &2i64.to_le_bytes());
        put(&mut b, 169, &317i64.to_le_bytes());
        let json = serde_json::json!({ "NameMap": ["A"], "Exports": [{ "$type": "NormalExport", "OriginalUnversionedHeader": {
            "Fragments": [{ "SkipNum": 0, "ValueNum": 1, "bHasAnyZeroes": true, "bIsLast": true }], "ZeroMask": [true] } }] });
        assert_eq!(write(&b, &truncated, &json).unwrap_err(), "truncated header");
    }

    #[test]
    fn no_single_byte_change_or_cut_panics() {
        let (ua, ue, json) = tiny();
        for o in 0..ua.len() {
            let _ = write(&ua[..o], &ue, &json);
            for v in [0x00, 0x7f, 0x80, 0xff] {
                let mut b = ua.clone();
                b[o] = v;
                let _ = write(&b, &ue, &json);
            }
        }
    }
}
