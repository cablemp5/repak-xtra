//! A cooked 5.3 zen package and its material instance values, read only when writing them back gives the exact bytes.

use crate::xtra_asset_read::NAME;
use crate::xtra_mi_read::Schema;

type Res<T> = Result<T, String>;

const SUMMARY: usize = 52;

/// Cooked without editor data, its properties stored by index: the one kind Values reads.
pub(crate) const COOKED: u32 = 0x8000_2200;
/// The same with every property stored beside its name, type, and length.
pub(crate) const TAGGED: u32 = 0x8000_0200;
pub(crate) fn cooked(flags: u32) -> Res<()> {
    ensure(flags == COOKED, "package flags").map_err(|e| format!("{e} {flags:x}"))
}
const MIC: &str = "MaterialInstanceConstant";
/// The one other class a material instance's package may hold here: names and texts an importer left, which no object points out of.
pub(crate) const USER_DATA: &str = "DatasmithAssetUserData";
pub(crate) const TEXTS: &str = "Map<Name,Str>";

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn get<const N: usize>(b: &[u8], o: usize) -> Res<[u8; N]> {
    b.get(o..o.checked_add(N).ok_or("offset")?).and_then(|s| s.try_into().ok()).ok_or_else(|| "the package ends early".into())
}
fn u32_at(b: &[u8], o: usize) -> Res<u32> {
    get::<4>(b, o).map(u32::from_le_bytes)
}
fn u64_at(b: &[u8], o: usize) -> Res<u64> {
    get::<8>(b, o).map(u64::from_le_bytes)
}
fn at(b: &[u8], o: usize) -> Res<usize> {
    u32_at(b, o).map(|v| v as usize)
}

/// CityHash64 1.1, the hash zen packages store for names and public exports.
#[allow(clippy::many_single_char_names, clippy::cast_possible_truncation)] // the reference implementation's names, and its length folded into 32 bits
pub(crate) fn city64(s: &[u8]) -> u64 {
    const K0: u64 = 0xc3a5_c85c_97cb_3127;
    const K1: u64 = 0xb492_b66f_be98_f273;
    const K2: u64 = 0x9ae1_6a3b_2f90_404f;
    let f64_ = |o: usize| u64::from_le_bytes(s[o..o + 8].try_into().unwrap_or_default());
    let f32_ = |o: usize| u64::from(u32::from_le_bytes(s[o..o + 4].try_into().unwrap_or_default()));
    let rot = |v: u64, r: u32| v.rotate_right(r);
    let mix = |v: u64| v ^ (v >> 47);
    let h16 = |u: u64, v: u64, mul: u64| {
        let a = mix((u ^ v).wrapping_mul(mul));
        mix((v ^ a).wrapping_mul(mul)).wrapping_mul(mul)
    };
    let len = s.len();
    let l = len as u64;
    let mul = K2.wrapping_add(l.wrapping_mul(2));
    if len <= 16 {
        if len >= 8 {
            let a = f64_(0).wrapping_add(K2);
            let b = f64_(len - 8);
            let c = rot(b, 37).wrapping_mul(mul).wrapping_add(a);
            let d = rot(a, 25).wrapping_add(b).wrapping_mul(mul);
            return h16(c, d, mul);
        }
        if len >= 4 {
            return h16(l.wrapping_add(f32_(0) << 3), f32_(len - 4), mul);
        }
        if len > 0 {
            let y = u32::from(s[0]).wrapping_add(u32::from(s[len >> 1]) << 8);
            let z = (len as u32).wrapping_add(u32::from(s[len - 1]) << 2);
            return mix(u64::from(y).wrapping_mul(K2) ^ u64::from(z).wrapping_mul(K0)).wrapping_mul(K2);
        }
        return K2;
    }
    if len <= 32 {
        let a = f64_(0).wrapping_mul(K1);
        let b = f64_(8);
        let c = f64_(len - 8).wrapping_mul(mul);
        let d = f64_(len - 16).wrapping_mul(K2);
        return h16(rot(a.wrapping_add(b), 43).wrapping_add(rot(c, 30)).wrapping_add(d), a.wrapping_add(rot(b.wrapping_add(K2), 18)).wrapping_add(c), mul);
    }
    if len <= 64 {
        let a = f64_(0).wrapping_mul(K2);
        let b = f64_(8);
        let c = f64_(len - 24);
        let d = f64_(len - 32);
        let e = f64_(16).wrapping_mul(K2);
        let f = f64_(24).wrapping_mul(9);
        let g = f64_(len - 8);
        let h = f64_(len - 16).wrapping_mul(mul);
        let u = rot(a.wrapping_add(g), 43).wrapping_add(rot(b, 30).wrapping_add(c).wrapping_mul(9));
        let v = (a.wrapping_add(g) ^ d).wrapping_add(f).wrapping_add(1);
        let w = u.wrapping_add(v).wrapping_mul(mul).swap_bytes().wrapping_add(h);
        let x = rot(e.wrapping_add(f), 42).wrapping_add(c);
        let y = v.wrapping_add(w).wrapping_mul(mul).swap_bytes().wrapping_add(g).wrapping_mul(mul);
        let z = e.wrapping_add(f).wrapping_add(c);
        let a = x.wrapping_add(z).wrapping_mul(mul).wrapping_add(y).swap_bytes().wrapping_add(b);
        let b = mix(z.wrapping_add(a).wrapping_mul(mul).wrapping_add(d).wrapping_add(h)).wrapping_mul(mul);
        return b.wrapping_add(x);
    }
    CityEnd::new(s).finish(s)
}

/// What CityHash64 makes of the last 64 bytes and the length of a text over 64 bytes: the same for all that share those.
#[derive(Clone, Copy)]
pub(crate) struct CityEnd {
    x: u64,
    y: u64,
    z: u64,
    v: (u64, u64),
    w: (u64, u64),
}

#[allow(clippy::many_single_char_names)] // the reference implementation's names
impl CityEnd {
    const K1: u64 = 0xb492_b66f_be98_f273;
    const K2: u64 = 0x9ae1_6a3b_2f90_404f;
    const MUL: u64 = 0x9ddf_ea08_eb38_2d69;

    #[inline]
    fn at(b: &[u8; 64], o: usize) -> u64 {
        u64::from_le_bytes(b[o..o + 8].try_into().unwrap_or_default())
    }

    #[inline]
    fn mix(v: u64) -> u64 {
        v ^ (v >> 47)
    }

    #[inline]
    fn h16(u: u64, v: u64) -> u64 {
        let a = Self::mix((u ^ v).wrapping_mul(Self::MUL));
        Self::mix((v ^ a).wrapping_mul(Self::MUL)).wrapping_mul(Self::MUL)
    }

    #[inline]
    fn weak(s: &[u8; 64], o: usize, a: u64, b: u64) -> (u64, u64) {
        let [w, x, y, z] = [0, 8, 16, 24].map(|i| Self::at(s, o + i));
        let a = a.wrapping_add(w);
        let b = b.wrapping_add(a).wrapping_add(z).rotate_right(21);
        let c = a.wrapping_add(x).wrapping_add(y);
        (c.wrapping_add(z), b.wrapping_add(c.rotate_right(44)).wrapping_add(a))
    }

    /// `s` is over 64 bytes long.
    pub(crate) fn new(s: &[u8]) -> CityEnd {
        let (end, len) = (s.last_chunk().unwrap_or(&[0; 64]), s.len() as u64);
        let x = Self::at(end, 24);
        let y = Self::at(end, 48).wrapping_add(Self::at(end, 8));
        let z = Self::h16(Self::at(end, 16).wrapping_add(len), Self::at(end, 40));
        CityEnd { x: x.wrapping_mul(Self::K1), y, z, v: Self::weak(end, 0, len, z), w: Self::weak(end, 32, y.wrapping_add(Self::K1), x) }
    }

    /// The hash of `s`, which has the end and the length this was made of.
    #[inline]
    pub(crate) fn finish(self, s: &[u8]) -> u64 {
        let CityEnd { mut x, mut y, mut z, mut v, mut w } = self;
        let (blocks, _) = s[..(s.len() - 1) & !63].as_chunks::<64>();
        x = x.wrapping_add(blocks.first().map_or(0, |b| Self::at(b, 0)));
        for b in blocks {
            x = x.wrapping_add(y).wrapping_add(v.0).wrapping_add(Self::at(b, 8)).rotate_right(37).wrapping_mul(Self::K1);
            y = y.wrapping_add(v.1).wrapping_add(Self::at(b, 48)).rotate_right(42).wrapping_mul(Self::K1);
            x ^= w.1;
            y = y.wrapping_add(v.0).wrapping_add(Self::at(b, 40));
            z = z.wrapping_add(w.0).rotate_right(33).wrapping_mul(Self::K1);
            v = Self::weak(b, 0, v.1.wrapping_mul(Self::K1), x.wrapping_add(w.0));
            w = Self::weak(b, 32, z.wrapping_add(w.1), y.wrapping_add(Self::at(b, 16)));
            std::mem::swap(&mut z, &mut x);
        }
        let v0 = Self::h16(v.0, w.0).wrapping_add(Self::mix(y).wrapping_mul(Self::K1)).wrapping_add(z);
        Self::h16(v0, Self::h16(v.1, w.1).wrapping_add(x))
    }
}

/// CityHash64 of four texts of one length side by side, for texts over 16 bytes long.
#[cfg(target_arch = "x86_64")]
#[allow(clippy::many_single_char_names)] // the reference implementation's names
pub(crate) mod city_four {
    use super::CityEnd;
    use std::arch::x86_64::*;

    /// One number of each text.
    pub(crate) type Four = __m256i;

    #[inline]
    #[target_feature(enable = "avx2")]
    pub(crate) fn all(v: u64) -> Four {
        _mm256_set1_epi64x(v.cast_signed())
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn add(a: Four, b: Four) -> Four {
        _mm256_add_epi64(a, b)
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn xor(a: Four, b: Four) -> Four {
        _mm256_xor_si256(a, b)
    }
    /// The low 64 bits of each product.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn times(a: Four, b: Four) -> Four {
        let crossed = _mm256_mullo_epi32(a, _mm256_shuffle_epi32::<0b1011_0001>(b));
        let high = _mm256_slli_epi64::<32>(_mm256_add_epi32(crossed, _mm256_srli_epi64::<32>(crossed)));
        add(_mm256_mul_epu32(a, b), high)
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn rot<const RIGHT: i32, const LEFT: i32>(v: Four) -> Four {
        const { assert!(RIGHT + LEFT == 64) };
        _mm256_or_si256(_mm256_srli_epi64::<RIGHT>(v), _mm256_slli_epi64::<LEFT>(v))
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn mix(v: Four) -> Four {
        xor(v, _mm256_srli_epi64::<47>(v))
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn swap(v: Four) -> Four {
        const LAST_FIRST: [u8; 16] = [7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8];
        _mm256_shuffle_epi8(v, _mm256_broadcastsi128_si256(_mm_set_epi64x(i64::from_le_bytes(*LAST_FIRST.last_chunk().unwrap_or(&[0; 8])), i64::from_le_bytes(*LAST_FIRST.first_chunk().unwrap_or(&[0; 8])))))
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn h16(u: Four, v: Four, mul: Four) -> Four {
        let a = mix(times(xor(u, v), mul));
        times(mix(times(xor(v, a), mul)), mul)
    }

    /// What the last 64 bytes and the length come to: of each text, or the same for all four.
    #[derive(Clone, Copy)]
    pub(crate) struct End {
        x: Four,
        y: Four,
        z: Four,
        v: (Four, Four),
        w: (Four, Four),
    }

    impl End {
        #[inline]
        #[target_feature(enable = "avx2")]
        pub(crate) fn shared(e: &CityEnd) -> End {
            End { x: all(e.x), y: all(e.y), z: all(e.z), v: (all(e.v.0), all(e.v.1)), w: (all(e.w.0), all(e.w.1)) }
        }

        #[inline]
        #[target_feature(enable = "avx2")]
        fn of(len: usize, at: &impl Fn(usize) -> Four) -> End {
            let end = |o: usize| at(len - 64 + o);
            let x = end(24);
            let y = add(end(48), end(8));
            let z = h16(add(end(16), all(len as u64)), end(40), all(CityEnd::MUL));
            End { x: times(x, all(CityEnd::K1)), y, z, v: weak([end(0), end(8), end(16), end(24)], all(len as u64), z), w: weak([end(32), end(40), end(48), end(56)], add(y, all(CityEnd::K1)), x) }
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn weak([w, x, y, z]: [Four; 4], a: Four, b: Four) -> (Four, Four) {
        let a = add(a, w);
        let b = rot::<21, 43>(add(add(b, a), z));
        let c = add(add(a, x), y);
        (add(c, z), add(add(b, rot::<44, 20>(c)), a))
    }

    /// The hash of each text of `len` bytes. `at`: the eight bytes from a place of each. `end`: theirs when all share it, for a `len` over 64.
    #[inline]
    #[target_feature(enable = "avx2")]
    pub(crate) fn hash(len: usize, end: Option<End>, at: impl Fn(usize) -> Four) -> Four {
        let (k1, k2) = (all(CityEnd::K1), all(CityEnd::K2));
        let mul = all(CityEnd::K2.wrapping_add((len as u64).wrapping_mul(2)));
        if len <= 32 {
            let a = times(at(0), k1);
            let b = at(8);
            let c = times(at(len - 8), mul);
            let d = times(at(len - 16), k2);
            return h16(add(add(rot::<43, 21>(add(a, b)), rot::<30, 34>(c)), d), add(add(a, rot::<18, 46>(add(b, k2))), c), mul);
        }
        if len <= 64 {
            let nine = |v: Four| add(_mm256_slli_epi64::<3>(v), v);
            let a = times(at(0), k2);
            let b = at(8);
            let c = at(len - 24);
            let d = at(len - 32);
            let e = times(at(16), k2);
            let f = nine(at(24));
            let g = at(len - 8);
            let h = times(at(len - 16), mul);
            let u = add(rot::<43, 21>(add(a, g)), nine(add(rot::<30, 34>(b), c)));
            let v = add(add(xor(add(a, g), d), f), all(1));
            let w = add(swap(times(add(u, v), mul)), h);
            let x = add(rot::<42, 22>(add(e, f)), c);
            let y = times(add(swap(times(add(v, w), mul)), g), mul);
            let z = add(add(e, f), c);
            let a = add(swap(add(times(add(x, z), mul), y)), b);
            let b = times(mix(add(add(times(add(z, a), mul), d), h)), mul);
            return add(b, x);
        }
        let End { mut x, mut y, mut z, mut v, mut w } = end.unwrap_or_else(|| End::of(len, &at));
        x = add(x, at(0));
        for o in (0..(len - 1) & !63).step_by(64) {
            x = times(rot::<37, 27>(add(add(add(x, y), v.0), at(o + 8))), k1);
            y = times(rot::<42, 22>(add(add(y, v.1), at(o + 48))), k1);
            x = xor(x, w.1);
            y = add(add(y, v.0), at(o + 40));
            z = times(rot::<33, 31>(add(z, w.0)), k1);
            v = weak([at(o), at(o + 8), at(o + 16), at(o + 24)], times(v.1, k1), add(x, w.0));
            w = weak([at(o + 32), at(o + 40), at(o + 48), at(o + 56)], add(z, w.1), add(y, at(o + 16)));
            std::mem::swap(&mut z, &mut x);
        }
        let mul = all(CityEnd::MUL);
        h16(add(add(h16(v.0, w.0, mul), times(mix(y), k1)), z), add(h16(v.1, w.1, mul), x), mul)
    }
}

/// The hash a name batch stores: CityHash64 of the lowercase name, Latin-1 bytes or UTF-16 when wide.
pub(crate) fn name_hash(text: &str) -> u64 {
    let lower = text.to_lowercase();
    if lower.chars().all(|c| u32::from(c) <= 0x7f) {
        city64(lower.as_bytes())
    } else {
        city64(&lower.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
    }
}

/// The hash a top-level public export is found by: CityHash64 of its lowercase name as UTF-16.
pub(crate) fn export_hash(name: &str) -> u64 {
    city64(&name.to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
}

/// A name and the hash its batch stores for it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Name {
    pub(crate) text: String,
    pub(crate) hash: u64,
}

/// A name batch: the hash version, then each name with its hash.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Names {
    pub(crate) version: u64,
    pub(crate) names: Vec<Name>,
}

impl Names {
    fn read(b: &[u8], o: &mut usize) -> Res<Names> {
        let count = at(b, *o)?;
        *o += 4;
        if count == 0 {
            return Ok(Names::default());
        }
        // each name takes at least its hash and its header
        ensure(count.checked_mul(10).is_some_and(|n| n <= b.len().saturating_sub(*o)), "name count")?;
        let bytes = at(b, *o)?;
        let version = u64_at(b, *o + 4)?;
        *o += 12;
        let hashes: Vec<u64> = (0..count).map(|i| u64_at(b, *o + 8 * i)).collect::<Res<_>>()?;
        *o += 8 * count;
        let heads = b.get(*o..*o + 2 * count).ok_or("name headers")?.to_vec();
        *o += 2 * count;
        let strings = b.get(*o..o.checked_add(bytes).ok_or("name bytes")?).ok_or("name strings")?;
        #[cfg(test)]
        crate::xtra_asset_read::longest_name(&heads);
        let (mut names, mut s) = (Vec::with_capacity(count), 0usize);
        for (h, hash) in heads.chunks_exact(2).zip(hashes) {
            let (wide, len) = (h[0] & 0x80 != 0, (usize::from(h[0] & 0x7f) << 8) | usize::from(h[1]));
            ensure(len <= NAME, "a name longer than the engine takes")?;
            let text = if wide {
                let w: Vec<u16> = strings.get(s..s + 2 * len).ok_or("a wide name")?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                s += 2 * len;
                String::from_utf16(&w).map_err(|_| "a wide name")?
            } else {
                let t = strings.get(s..s + len).ok_or("a name")?;
                s += len;
                t.iter().map(|&c| char::from(c)).collect()
            };
            names.push(Name { text, hash });
        }
        ensure(s == bytes, "name string bytes")?;
        *o += bytes;
        Ok(Names { version, names })
    }

    #[allow(clippy::cast_possible_truncation)] // lengths are checked under 32768 and counts against the package
    fn write(&self, out: &mut Vec<u8>) -> Res<()> {
        out.extend((self.names.len() as u32).to_le_bytes());
        if self.names.is_empty() {
            return Ok(());
        }
        let (mut heads, mut strings) = (Vec::new(), Vec::new());
        for n in &self.names {
            let wide = n.text.chars().any(|c| u32::from(c) > 0x7f);
            let len = if wide {
                let w: Vec<u16> = n.text.encode_utf16().collect();
                w.iter().for_each(|c| strings.extend(c.to_le_bytes()));
                w.len()
            } else {
                strings.extend(n.text.bytes());
                n.text.len()
            };
            ensure(len < 0x8000, "a name too long")?;
            heads.extend([(len >> 8) as u8 | if wide { 0x80 } else { 0 }, len as u8]);
        }
        out.extend((strings.len() as u32).to_le_bytes());
        out.extend(self.version.to_le_bytes());
        self.names.iter().for_each(|n| out.extend(n.hash.to_le_bytes()));
        out.extend(heads);
        out.extend(strings);
        Ok(())
    }
}

/// One export map entry and its serialized data.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Export {
    pub(crate) name: u64,
    pub(crate) outer: u64,
    pub(crate) class: u64,
    pub(crate) super_index: u64,
    pub(crate) template: u64,
    pub(crate) public_hash: u64,
    pub(crate) flags: u32,
    pub(crate) filter: [u8; 4],
    pub(crate) data: Vec<u8>,
}

/// A zen package's every part, in the order it is written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Package {
    /// the engine's and plugins' versions, which a cook can write after the summary
    pub(crate) versions: Vec<u8>,
    pub(crate) name: u64,
    pub(crate) flags: u32,
    pub(crate) cooked_header_size: u32,
    pub(crate) names: Names,
    /// the bulk data map, its size first
    pub(crate) bulk: Vec<u8>,
    /// zeros up to the export hashes (xtra_asset_read::is_pad)
    pub(crate) pad: Vec<u8>,
    pub(crate) public_hashes: Vec<u64>,
    pub(crate) imports: Vec<u64>,
    pub(crate) exports: Vec<Export>,
    /// (export, command) pairs: create then serialize
    pub(crate) bundles: Vec<[u32; 2]>,
    /// per export: first entry, then the four dependency counts
    pub(crate) dep_headers: Vec<[u32; 5]>,
    pub(crate) dep_entries: Vec<i32>,
    pub(crate) imported: Names,
    pub(crate) imported_numbers: Vec<u32>,
    /// what follows the last export's data (the package tag)
    pub(crate) tail: Vec<u8>,
}

impl Package {
    /// A mapped name of this package's own batch as text, its number spelled as a suffix.
    #[allow(clippy::cast_possible_truncation)] // an FName is an index word then a number word
    pub(crate) fn name_of(&self, w: u64) -> Option<String> {
        // the index word's top two bits name the batch: 0 is the package's own
        if (w as u32) >> 30 != 0 {
            return None;
        }
        let n = self.names.names.get((w & 0x3fff_ffff) as usize)?;
        let num = (w >> 32) as u32;
        if num > i32::MAX as u32 {
            return None;
        }
        Some(if num == 0 { n.text.clone() } else { format!("{}_{}", n.text, num - 1) })
    }

    /// The package's own path.
    pub(crate) fn own_name(&self) -> Option<String> {
        self.name_of(self.name)
    }

    /// What an import of this package needs: its names, public hashes, imports, and export table.
    pub(crate) fn header_only(mut self) -> Package {
        self.exports.iter_mut().for_each(|e| e.data = Vec::new());
        self.bulk = Vec::new();
        self.tail = Vec::new();
        self
    }

    /// The package, only when writing it back gives these exact bytes. One with versions is declined: no rewrite of those is proven.
    pub(crate) fn read(b: &[u8]) -> Res<Package> {
        let p = Self::read_any(b)?;
        ensure(p.versions.is_empty(), "versioned")?;
        Ok(p)
    }

    /// The same, with or without versions.
    pub(crate) fn read_any(b: &[u8]) -> Res<Package> {
        #[cfg(test)]
        tests::READS.with(|n| n.set(n.get() + 1));
        let p = Self::parse(b, true)?.0;
        ensure(p.writes_as(b)?, "does not write back the same")?;
        Ok(p)
    }

    /// The package without its exports' data, and how long each one's is, from bytes that hold at least its header.
    pub(crate) fn head(b: &[u8]) -> Res<(Package, Vec<u64>)> {
        Self::parse(b, false)
    }

    fn parse(b: &[u8], whole: bool) -> Res<(Package, Vec<u64>)> {
        let versions = match u32_at(b, 0)? {
            0 => 0,
            1 => at(b, SUMMARY + 16)?.checked_mul(20).and_then(|n| n.checked_add(20)).ok_or("versions")?,
            _ => return Err("a package header of no known shape".into()),
        };
        let header = at(b, 4)?;
        let offs: Vec<usize> = (0..7).map(|i| at(b, 24 + 4 * i)).collect::<Res<_>>()?;
        let [hashes, im, ex, bu, dh, de, pk] = offs[..] else { return Err("offsets".into()) };
        ensure([SUMMARY, hashes, im, ex, bu, dh, de, pk, header, b.len()].is_sorted(), "offsets out of order")?;
        ensure((im - hashes) % 8 == 0 && (ex - im) % 8 == 0 && (bu - ex) % 72 == 0 && (dh - bu) % 8 == 0 && (de - dh) % 20 == 0 && (pk - de) % 4 == 0, "table sizes")?;
        let versions = b[..header].get(SUMMARY..).and_then(|b| b.get(..versions)).ok_or("versions")?.to_vec();
        let mut o = SUMMARY + versions.len();
        let names = Names::read(&b[..header], &mut o)?;
        let size = usize::try_from(u64_at(b, o)?).map_err(|_| "bulk data map")?;
        let end = o.checked_add(8).and_then(|e| e.checked_add(size)).ok_or("bulk data map")?;
        let pad = b.get(end..hashes).filter(|p| crate::xtra_asset_read::is_pad(p)).ok_or("the bulk data map does not end at the export hashes")?.to_vec();
        let bulk = b[o..end].to_vec();
        let words = |from: usize, to: usize| (from..to).step_by(8).map(|i| u64_at(b, i)).collect::<Res<Vec<u64>>>();
        let (public_hashes, imports) = (words(hashes, im)?, words(im, ex)?);
        let (mut exports, mut sizes) = (Vec::new(), Vec::new());
        let mut cursor = header;
        for e in b[ex..bu].chunks_exact(72) {
            let (off, len) = (u64_at(e, 0)?, u64_at(e, 8)?);
            ensure(usize::try_from(off).ok() == Some(cursor - header), "export data out of order")?;
            let end = usize::try_from(len).ok().and_then(|l| cursor.checked_add(l)).filter(|&x| !whole || x <= b.len()).ok_or("export size")?;
            let w = |i: usize| u64_at(e, i);
            sizes.push(len);
            exports.push(Export { name: w(16)?, outer: w(24)?, class: w(32)?, super_index: w(40)?, template: w(48)?, public_hash: w(56)?, flags: u32_at(e, 64)?, filter: get::<4>(e, 68)?, data: if whole { b[cursor..end].to_vec() } else { Vec::new() } });
            cursor = end;
        }
        let bundles = (bu..dh).step_by(8).map(|i| Ok([u32_at(b, i)?, u32_at(b, i + 4)?])).collect::<Res<Vec<_>>>()?;
        let dep_headers = (dh..de).step_by(20).map(|i| Ok([u32_at(b, i)?, u32_at(b, i + 4)?, u32_at(b, i + 8)?, u32_at(b, i + 12)?, u32_at(b, i + 16)?])).collect::<Res<Vec<_>>>()?;
        #[allow(clippy::cast_possible_wrap)] // a package index is signed
        let dep_entries = (de..pk).step_by(4).map(|i| u32_at(b, i).map(|v| v as i32)).collect::<Res<Vec<_>>>()?;
        let mut o = pk;
        let imported = Names::read(&b[..header], &mut o)?;
        let imported_numbers = (0..imported.names.len()).map(|i| u32_at(b, o + 4 * i)).collect::<Res<Vec<_>>>()?;
        ensure(o + 4 * imported_numbers.len() == header, "the header does not end at the export data")?;
        ensure(imported_numbers.iter().all(|&n| n <= i32::MAX as u32), "an imported package number")?;
        let tail = if whole { b[cursor..].to_vec() } else { Vec::new() };
        Ok((Package { versions, name: u64_at(b, 8)?, flags: u32_at(b, 16)?, cooked_header_size: u32_at(b, 20)?, names, bulk, pad, public_hashes, imports, exports, bundles, dep_headers, dep_entries, imported, imported_numbers, tail }, sizes))
    }

    // Use the same serialization for a byte-for-byte check without building another copy of the payload.
    fn writes_as(&self, bytes: &[u8]) -> Res<bool> {
        let header = self.write_header()?;
        let Some(rest) = bytes.strip_prefix(header.as_slice()) else { return Ok(false) };
        Ok(self.body().try_fold(rest, |rest, part| rest.strip_prefix(part)) == Some(&[][..]))
    }

    pub(crate) fn write(&self) -> Res<Vec<u8>> {
        let mut out = self.write_header()?;
        out.reserve(self.body().map(<[u8]>::len).sum());
        self.body().for_each(|part| out.extend_from_slice(part));
        Ok(out)
    }

    fn body(&self) -> impl Iterator<Item = &[u8]> {
        self.exports.iter().map(|e| e.data.as_slice()).chain(std::iter::once(self.tail.as_slice()))
    }

    #[allow(clippy::cast_possible_truncation)] // a package is far under 4 GB
    fn write_header(&self) -> Res<Vec<u8>> {
        let mut out = vec![0u8; SUMMARY];
        out.extend(&self.versions);
        self.names.write(&mut out)?;
        out.extend(&self.bulk);
        out.extend(&self.pad);
        let mut offs = vec![out.len()];
        self.public_hashes.iter().for_each(|h| out.extend(h.to_le_bytes()));
        offs.push(out.len());
        self.imports.iter().for_each(|h| out.extend(h.to_le_bytes()));
        offs.push(out.len());
        let mut serial = 0u64;
        for e in &self.exports {
            out.extend(serial.to_le_bytes());
            out.extend((e.data.len() as u64).to_le_bytes());
            [e.name, e.outer, e.class, e.super_index, e.template, e.public_hash].iter().for_each(|w| out.extend(w.to_le_bytes()));
            out.extend(e.flags.to_le_bytes());
            out.extend(e.filter);
            serial += e.data.len() as u64;
        }
        offs.push(out.len());
        self.bundles.iter().flatten().for_each(|w| out.extend(w.to_le_bytes()));
        offs.push(out.len());
        self.dep_headers.iter().flatten().for_each(|w| out.extend(w.to_le_bytes()));
        offs.push(out.len());
        self.dep_entries.iter().for_each(|w| out.extend(w.to_le_bytes()));
        offs.push(out.len());
        self.imported.write(&mut out)?;
        ensure(self.imported_numbers.len() == self.imported.names.len(), "imported package numbers")?;
        self.imported_numbers.iter().for_each(|w| out.extend(w.to_le_bytes()));
        let header = out.len() as u32;
        let mut s = Vec::with_capacity(SUMMARY);
        s.extend(u32::from(!self.versions.is_empty()).to_le_bytes());
        s.extend(header.to_le_bytes());
        s.extend(self.name.to_le_bytes());
        s.extend(self.flags.to_le_bytes());
        s.extend(self.cooked_header_size.to_le_bytes());
        offs.iter().for_each(|o| s.extend((*o as u32).to_le_bytes()));
        out[..SUMMARY].copy_from_slice(&s);
        Ok(out)
    }
}

/// A property's value as stored: fixed bytes, a struct's own properties, or an array's elements.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Val {
    Raw(Vec<u8>),
    Struct(Props),
    Array(Vec<Val>),
}

/// One serialized property: its index in the class, its USMAP name and type, and its value (None when the header marks it zero).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Prop {
    pub(crate) index: u32,
    pub(crate) name: &'static str,
    pub(crate) t: &'static str,
    pub(crate) val: Option<Val>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Props {
    pub(crate) ty: &'static str,
    /// how many properties the class has, which sets the header's trailing skip when nothing is serialized
    pub(crate) total: u32,
    pub(crate) props: Vec<Prop>,
}

pub(crate) const NANITE: &str = "Struct<MaterialOverrideNanite>";
/// The Nanite override of a cooked material that has none: a cooked flag, no material, and its one property marked zero.
pub(crate) const NO_NANITE: [u8; 11] = [1, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x03, 1];

/// Bytes of a value that is written as it is, by its USMAP type
fn width(t: &str) -> Option<usize> {
    Some(match t {
        "Bool" | "Byte" | "Int8" => 1,
        "Int16" | "UInt16" => 2,
        "Int" | "UInt32" | "Float" | "Object" => 4,
        "Int64" | "UInt64" | "Double" | "Name" => 8,
        "Struct<Guid>" | "Struct<LinearColor>" => 16,
        _ if t.starts_with("Enum<") && !t.contains(',') => 1,
        _ => return None,
    })
}

fn inside<'a>(t: &'a str, pre: &str) -> Option<&'a str> {
    t.strip_prefix(pre)?.strip_suffix('>')
}

struct Cursor<'a> {
    b: &'a [u8],
    o: usize,
    s: &'a Schema,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Res<&[u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n).ok_or("length")?).ok_or("export data ends early")?;
        self.o += n;
        Ok(s)
    }
    fn count(&mut self) -> Res<usize> {
        let n = u32_at(self.b, self.o)? as usize;
        self.o += 4;
        // each element takes at least a byte
        ensure(n <= self.b.len().saturating_sub(self.o), "count")?;
        Ok(n)
    }

    fn props(&mut self, ty: &str, d: u32) -> Res<Props> {
        ensure(d < 32, "nesting")?;
        let (ty, fields) = self.s.class_of(ty).ok_or_else(|| format!("{ty} is not read here"))?;
        let (mut frags, mut nz) = (Vec::new(), 0usize);
        loop {
            let h = u16::from_le_bytes(get::<2>(self.b, self.o)?);
            self.o += 2;
            frags.push(h);
            if h & 128 != 0 {
                nz += usize::from(h >> 9);
            }
            if h & 256 != 0 {
                break;
            }
            ensure(frags.len() < 4096, "header fragments")?;
        }
        let mask = self.take(crate::xtra_layout_write::mask_len(nz))?.to_vec();
        let (mut props, mut index, mut z) = (Vec::new(), 0u32, 0usize);
        for h in frags {
            index += u32::from(h & 127);
            for _ in 0..(h >> 9) {
                let &(name, t) = fields.get(&index).ok_or_else(|| format!("{ty} index {index}"))?;
                ensure(!name.ends_with(']'), "a fixed-size array")?;
                let zero = h & 128 != 0 && {
                    z += 1;
                    mask[(z - 1) / 8] & (1 << ((z - 1) % 8)) != 0
                };
                let val = if zero { None } else { Some(self.val(t, d).map_err(|e| format!("{e} in {ty}.{name}"))?) };
                props.push(Prop { index, name, t, val });
                index += 1;
            }
        }
        #[allow(clippy::cast_possible_truncation)] // a class has far under 4G properties
        Ok(Props { ty, total: fields.len() as u32, props })
    }

    fn val(&mut self, t: &str, d: u32) -> Res<Val> {
        if let Some(n) = width(t) {
            return Ok(Val::Raw(self.take(n)?.to_vec()));
        }
        if t == "Str" {
            let n = u32_at(self.b, self.o)? as i32;
            let len = 4 + n.unsigned_abs() as usize * if n < 0 { 2 } else { 1 };
            return Ok(Val::Raw(self.take(len)?.to_vec()));
        }
        if t == TEXTS {
            let from = self.o;
            ensure(self.take(4)? == [0; 4], "a map that removes keys")?;
            for _ in 0..self.count()? {
                self.take(8)?;
                self.val("Str", d)?;
            }
            return Ok(Val::Raw(self.b[from..self.o].to_vec()));
        }
        if t == NANITE && self.s.nanite && self.b.get(self.o..self.o + NO_NANITE.len()) == Some(&NO_NANITE) {
            return Ok(Val::Raw(self.take(NO_NANITE.len())?.to_vec()));
        }
        if let Some(st) = inside(t, "Struct<") {
            ensure(!crate::xtra_native_route::CUSTOM.contains(&st), "a struct read its own way")?;
            return Ok(Val::Struct(self.props(st, d + 1)?));
        }
        if let Some(inner) = inside(t, "Array<") {
            ensure(width(inner).is_some() || inner == "Str" || inside(inner, "Struct<").is_some(), "an array of this type")?;
            let n = self.count()?;
            return Ok(Val::Array((0..n).map(|_| self.val(inner, d + 1)).collect::<Res<_>>()?));
        }
        Err(format!("{t} is not read here"))
    }
}

/// An unversioned header for a class of `total` properties, with these serialized (index, zero), as UE's FUnversionedHeaderBuilder writes it.
#[allow(clippy::cast_possible_truncation)] // fragment fields are kept under 128
pub(crate) fn header(marks: &[(u32, bool)], total: u32) -> Vec<u8> {
    // (skip, count, any zero)
    let mut frags: Vec<(u16, u16, bool)> = vec![(0, 0, false)];
    let mut mask: Vec<bool> = Vec::new();
    fn trim(frags: &[(u16, u16, bool)], mask: &mut Vec<bool>) {
        if let Some(f) = frags.last().filter(|f| !f.2) {
            mask.truncate(mask.len() - usize::from(f.1));
        }
    }
    let exclude = |frags: &mut Vec<(u16, u16, bool)>, mask: &mut Vec<bool>| {
        if frags.last().is_some_and(|f| f.1 > 0 || f.0 == 127) {
            trim(frags, mask);
            frags.push((0, 0, false));
        }
        if let Some(f) = frags.last_mut() {
            f.0 += 1;
        }
    };
    let mut next = 0u32;
    for &(i, zero) in marks {
        (next..i).for_each(|_| exclude(&mut frags, &mut mask));
        if frags.last().is_some_and(|f| f.1 == 127) {
            trim(&frags, &mut mask);
            frags.push((0, 0, false));
        }
        mask.push(zero);
        if let Some(f) = frags.last_mut() {
            f.2 |= zero;
            f.1 += 1;
        }
        next = i + 1;
    }
    (next..total).for_each(|_| exclude(&mut frags, &mut mask));
    trim(&frags, &mut mask);
    while frags.len() > 1 && frags.last().is_some_and(|f| f.1 == 0) {
        frags.pop();
    }
    let n = frags.len();
    let mut out = Vec::new();
    for (k, (skip, count, z)) in frags.into_iter().enumerate() {
        let h = skip | if z { 128 } else { 0 } | if k + 1 == n { 256 } else { 0 } | (count << 9);
        out.extend(h.to_le_bytes());
    }
    let mut bytes = vec![0u8; crate::xtra_layout_write::mask_len(mask.len())];
    mask.iter().enumerate().filter(|(_, z)| **z).for_each(|(i, _)| bytes[i / 8] |= 1 << (i % 8));
    out.extend(bytes);
    out
}

fn write_props(p: &Props, out: &mut Vec<u8>) {
    let marks: Vec<(u32, bool)> = p.props.iter().map(|x| (x.index, x.val.is_none())).collect();
    out.extend(header(&marks, p.total));
    p.props.iter().filter_map(|x| x.val.as_ref()).for_each(|v| write_val(v, out));
}

#[allow(clippy::cast_possible_truncation)] // an array read from a package has under 4G elements
fn write_val(v: &Val, out: &mut Vec<u8>) {
    match v {
        Val::Raw(b) => out.extend(b),
        Val::Struct(p) => write_props(p, out),
        Val::Array(items) => {
            out.extend((items.len() as u32).to_le_bytes());
            items.iter().for_each(|i| write_val(i, out));
        }
    }
}

/// The pairs of a map of texts by name: each name, and its text without the end mark.
pub(crate) fn texts(p: &Package, b: &[u8]) -> Res<Vec<(String, String)>> {
    let mut o = 8;
    (0..at(b, 4)?)
        .map(|_| {
            let (name, n) = (p.name_of(u64_at(b, o)?).ok_or("a name")?, at(b, o + 8)?);
            let text = b.get(o + 12..(o + 12).checked_add(n).ok_or("length")?).and_then(|t| t.split_last()).filter(|(end, t)| **end == 0 && t.iter().all(|c| (32..127).contains(c))).ok_or("a text that is not plain")?;
            o += 12 + n;
            Ok((name, String::from_utf8_lossy(text.1).into_owned()))
        })
        .collect()
}

/// A material instance's package: where the instance is among its exports, and the class of each. Only user data may sit beside it.
pub(crate) fn instance<'a>(p: &Package, scripts: &'a std::collections::HashMap<u64, (String, String)>) -> Res<(usize, Vec<&'a str>)> {
    let classes: Vec<&str> = p.exports.iter().map(|e| scripts.get(&e.class).map(|c| c.0.as_str()).filter(|c| [MIC, USER_DATA].contains(c))).collect::<Option<_>>().ok_or("not a material instance")?;
    let main = classes.iter().position(|c| *c == MIC).ok_or("not a material instance")?;
    Ok((main, classes))
}

/// An export's properties and the bytes after them (the object GUID flag and the class's own data).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Values {
    pub(crate) props: Props,
    pub(crate) rest: Vec<u8>,
}

impl Values {
    /// An export's data of class `ty`, only when writing it back gives the same bytes.
    pub(crate) fn read(data: &[u8], ty: &str, s: &Schema) -> Res<Values> {
        let mut c = Cursor { b: data, o: 0, s };
        let props = c.props(ty, 0)?;
        let v = Values { props, rest: data[c.o..].to_vec() };
        ensure(v.write() == data, "values do not write back the same")?;
        Ok(v)
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_props(&self.props, &mut out);
        out.extend(&self.rest);
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// how many packages this thread parsed and wrote back
        pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(crate) fn names(list: &[&str]) -> Names {
        Names { version: 0xC164_0000, names: list.iter().enumerate().map(|(i, t)| Name { text: (*t).into(), hash: i as u64 }).collect() }
    }

    pub(crate) fn sample() -> Package {
        let e = |data: Vec<u8>| Export { name: 1, outer: 0, class: (1 << 62) | 5, super_index: u64::MAX, template: (1 << 62) | 6, public_hash: 77, flags: 8, filter: [0; 4], data };
        Package {
            versions: vec![],
            name: 0,
            flags: COOKED,
            cooked_header_size: 900,
            names: names(&["/Game/M/MI_A", "MI_A", "\u{88c5}\u{5907}"]),
            bulk: 0u64.to_le_bytes().to_vec(),
            pad: vec![],
            public_hashes: vec![11, 12],
            imports: vec![(1 << 62) | 5, (2 << 62) | 1],
            exports: vec![e(vec![0x01, 0x03, 5, 0, 0, 0, 0, 0, 0, 0]), e(vec![0, 1, 0, 0, 0, 0])],
            bundles: vec![[0, 0], [1, 0], [0, 1], [1, 1]],
            dep_headers: vec![[0, 1, 0, 0, 0], [u32::MAX, 0, 0, 0, 0]],
            dep_entries: vec![-1],
            imported: names(&["/Game/T/T_B"]),
            imported_numbers: vec![0],
            tail: vec![0xC1, 0x83, 0x2A, 0x9E],
        }
    }

    #[test]
    fn a_text_over_64_bytes_hashes_the_same_alone_or_with_a_shared_end() {
        let text = |n: usize| (0..n).map(|i| i as u8).collect::<Vec<u8>>();
        for (n, hash) in [(65, 0xac58_9c99_0483_dd2e), (128, 0x10b1_5363_0af1_f395), (129, 0x46be_8f23_6f91_8770), (200, 0xf4d2_4e8c_7493_c3d8)] {
            assert_eq!(city64(&text(n)), hash, "{n} bytes");
        }
        let (mut one, mut two) = (text(200), text(200));
        one[..136].fill(1);
        two[..136].fill(2);
        let end = CityEnd::new(&one);
        assert_eq!((end.finish(&one), end.finish(&two)), (city64(&one), city64(&two)));
        assert_ne!(city64(&one), city64(&two));
    }

    #[test]
    fn only_a_nanite_override_of_nothing_is_read() {
        let mut s = Schema::of_class("M", &[(0, "NaniteOverrideMaterial", NANITE)]);
        let none = [&[0x00, 0x03][..], &NO_NANITE, &[0; 4]].concat();
        assert!(Values::read(&none, "M", &s).is_err(), "mappings that give the struct another shape");
        s.nanite = true;
        assert_eq!(Values::read(&none, "M", &s).unwrap().props.props[0].val, Some(Val::Raw(NO_NANITE.to_vec())));
        for (at, to) in [(2, 0), (6, 0xff), (12, 0)] {
            let mut b = none.clone();
            b[at] = to;
            assert!(Values::read(&b, "M", &s).unwrap_err().starts_with("a struct read its own way"), "byte {at}");
        }
    }

    #[test]
    fn a_package_writes_back_and_reads_the_same() {
        let p = sample();
        let b = p.write().unwrap();
        assert_eq!(Package::read(&b).unwrap(), p);
        assert_eq!(u32_at(&b, 4).unwrap() as usize, b.len() - 16 - 4, "the header ends where the export data begins");
        assert!(p.writes_as(&b).unwrap());
        let mut other = b.clone();
        for i in 0..b.len() {
            other[i] ^= 1;
            assert!(!p.writes_as(&other).unwrap(), "byte {i}");
            other[i] ^= 1;
            assert!(!p.writes_as(&b[..i]).unwrap(), "prefix {i}");
        }
        other.push(0);
        assert!(!p.writes_as(&other).unwrap());
    }

    #[test]
    fn a_name_longer_than_the_engine_takes_is_refused() {
        for c in ["n", "\u{88c5}"] {
            let of = |n: usize| {
                let mut p = sample();
                p.names.names[2].text = c.repeat(n);
                Package::read(&p.write().unwrap()).map(|_| ())
            };
            assert_eq!(of(1023), Ok(()));
            assert_eq!(of(1024), Err("a name longer than the engine takes".into()));
        }
    }

    #[test]
    fn a_package_with_versions_reads_whole_but_is_never_taken_for_one_without() {
        let mut p = sample();
        p.versions = [&[7u8; 16][..], &1u32.to_le_bytes(), &[9; 20]].concat();
        let b = p.write().unwrap();
        assert_eq!(Package::read_any(&b).unwrap(), p);
        assert_eq!(Package::read(&b).unwrap_err(), "versioned");
        for o in 0..b.len() {
            let _ = Package::read_any(&b[..o]);
        }
        let mut many = b;
        many[SUMMARY + 16..SUMMARY + 20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Package::read_any(&many).is_err());
    }

    #[test]
    fn no_byte_change_or_cut_of_a_package_panics_or_reads_other_bytes() {
        let b = sample().write().unwrap();
        for o in 0..b.len() {
            let _ = Package::read(&b[..o]);
            for v in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut x = b.clone();
                x[o] = v;
                if let Ok(p) = Package::read(&x) {
                    assert_eq!(p.write().unwrap(), x, "byte {o} = {v:#x}");
                }
            }
        }
    }

    /// Each material instance package of the listed mods and its game copy: (where, result)
    pub(crate) fn corpus_packages(each: &(dyn Fn(&str, &[u8], &Package, &Schema, &str) -> Res<()> + Sync)) -> std::collections::BTreeMap<String, (usize, String)> {
        use crate::xtra_iostore_read::{aes_key, Container, Index};
        use rayon::prelude::*;
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let (mods, paks) = (var("RX_MODS"), var("RX_PAKS"));
        let s = Schema::of(&crate::xtra_usmap_diff::Mapping::load(&var("RX_MI_USMAP")).unwrap()).unwrap();
        let key = aes_key();
        let scripts = crate::xtra_native_route::classes(&paks, &key).expect("script classes");
        let stock = Index::stock(&paks, &key).unwrap();
        let mut list: Vec<String> = std::env::var("RX_LISTS").expect("RX_LISTS").split(';').flat_map(|f| std::fs::read_to_string(f).unwrap().lines().map(|l| l.trim().trim_matches('"').to_string()).collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect();
        list.sort();
        list.dedup();
        let mut found: Vec<(String, Vec<u8>)> = Vec::new();
        for m in &list {
            let c = Container::open(&mods.join(m), &key).unwrap();
            for f in c.files().unwrap().into_iter().filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset")) {
                let b = c.read_entry(f.entry, &key).unwrap();
                found.push((format!("{m}:{}", f.raw), b));
            }
        }
        let class_of = |p: &Package| -> Option<String> {
            let names: Vec<&str> = p.exports.iter().map(|e| scripts.get(&e.class).map_or("", |c| c.0.as_str())).collect();
            names.iter().all(|n| *n == "MaterialInstanceConstant").then(|| "MaterialInstanceConstant".to_string())
        };
        let outcomes: Vec<(String, String)> = found
            .par_iter()
            .flat_map(|(at, b)| {
                let mut out = Vec::new();
                let Ok((p, _)) = Package::parse(b, true) else { return vec![(at.clone(), "mod declined: the package does not parse".to_string())] };
                if class_of(&p).is_none() {
                    return out;
                }
                let own = p.own_name().unwrap_or_default();
                let game = stock.package(&own, &key);
                for (side, bytes) in [("mod", Some(b.clone())), ("game", game)] {
                    let Some(bytes) = bytes else { continue };
                    let r = Package::read(&bytes).and_then(|p| each(side, &bytes, &p, &s, &own));
                    out.push((format!("{side} {at}"), r.map_or_else(|e| format!("{side} declined: {e}"), |()| format!("{side} same"))));
                }
                out
            })
            .collect();
        let mut tally = std::collections::BTreeMap::<String, (usize, String)>::new();
        for (at, k) in outcomes {
            tally.entry(k).or_insert((0, at)).0 += 1;
        }
        tally
    }

    #[test]
    #[ignore = "reads the corpus and batch mods' containers and the game's (RX_MODS, RX_PAKS, RX_LISTS, RX_MI_USMAP)"]
    fn material_packages_of_the_corpus_write_back_byte_for_byte() {
        let t = std::time::Instant::now();
        let fuzzed = std::sync::atomic::AtomicUsize::new(0);
        let tally = corpus_packages(&|side, bytes, p, s, _| {
            for e in &p.exports {
                Values::read(&e.data, "MaterialInstanceConstant", s)?;
            }
            if side == "game" {
                for n in p.names.names.iter().chain(&p.imported.names) {
                    assert_eq!(name_hash(&n.text), n.hash, "the stored hash of {}", n.text);
                }
                let named = |e: &Export| p.name_of(e.name).expect("an export's name");
                // a subobject's hash covers its path below the package, outers joined by '/'
                let path = |e: &Export| {
                    let mut at = named(e);
                    let mut o = e.outer;
                    while o != u64::MAX {
                        let outer = &p.exports[o as usize];
                        at = format!("{}/{at}", named(outer));
                        o = outer.outer;
                    }
                    at
                };
                for e in p.exports.iter().filter(|e| e.public_hash != 0) {
                    assert_eq!(export_hash(&path(e)), e.public_hash, "the public hash of {}", path(e));
                }
            }
            // a few real packages, every byte changed: each reads back its own bytes or declines, never panics
            if bytes.len() < 4096 && fuzzed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                for o in 0..bytes.len() {
                    for v in [0x00, 0x01, 0x80, 0xff] {
                        let mut x = bytes.to_vec();
                        x[o] = v;
                        if let Ok(q) = Package::read(&x) {
                            assert_eq!(q.write().unwrap(), x);
                            q.exports.iter().filter_map(|e| Values::read(&e.data, "MaterialInstanceConstant", s).ok().map(|v| (v, &e.data))).for_each(|(v, d)| assert_eq!(&v.write(), d));
                        }
                    }
                }
            }
            ensure(p.write()? == bytes, "package")
        });
        assert!(fuzzed.into_inner() >= 8, "fuzzed fewer than 8 real packages");
        eprintln!("{:.2} s\n{tally:#?}", t.elapsed().as_secs_f32());
        let count = |side: &str| tally.iter().filter(|(k, _)| k.starts_with(side)).map(|(_, t)| t.0).sum::<usize>();
        let same = |side: &str| tally.get(&format!("{side} same")).map_or(0, |t| t.0);
        assert!(count("game") >= 1000 && same("game") * 100 >= count("game") * 99, "{} of {} game copies write back the same", same("game"), count("game"));
        assert!(count("mod") >= 1000 && same("mod") * 10 >= count("mod") * 8, "{} of {} mod copies write back the same", same("mod"), count("mod"));
    }

    #[test]
    fn headers_match_ue_for_skips_zeroes_and_long_runs() {
        // P0 present, P3 zero: skip 0 count 1, then skip 2 count 1 with a zero and the last bit, then a one-bit mask
        assert_eq!(header(&[(0, false), (3, true)], 9), vec![0x00, 0x02, 0x82, 0x03, 0x01]);
        // nothing serialized: one fragment skipping every property
        assert_eq!(header(&[], 5), vec![0x05, 0x01]);
        // 130 values run past the 127 a fragment holds
        let run: Vec<(u32, bool)> = (0..130).map(|i| (i, false)).collect();
        assert_eq!(header(&run, 130), vec![0x00, 0xFE, 0x00, 0x07]);
        // a skip over 127 needs a second fragment
        assert_eq!(header(&[(200, false)], 201), vec![0x7F, 0x00, 0x49, 0x03]);
        // a zero only in the first fragment keeps only that fragment's bits
        assert_eq!(header(&[(0, true), (1, false), (5, false)], 6), vec![0x80, 0x04, 0x03, 0x03, 0x01]);
        // a trailing skip past 127 leaves no skip fragments behind
        assert_eq!(header(&[(0, false)], 200), vec![0x00, 0x03]);
    }

    #[test]
    fn counts_past_what_the_bytes_hold_decline() {
        // 100 names need at least 1000 bytes
        let mut b = 100u32.to_le_bytes().to_vec();
        b.resize(200, 0);
        assert_eq!(Names::read(&b, &mut 0), Err("name count".into()));
        let s = Schema::empty();
        let mut c = Cursor { b: &[5, 0, 0, 0, 1, 2], o: 0, s: &s };
        assert_eq!(c.count(), Err("count".into()));
    }

    #[test]
    fn only_the_package_batch_names_read_as_text() {
        let p = sample();
        assert_eq!(p.own_name().as_deref(), Some("/Game/M/MI_A"));
        assert_eq!(p.name_of(1 | (3 << 32)).as_deref(), Some("MI_A_2"));
        assert_eq!(p.name_of(1 | (1 << 30)), None);
        assert_eq!(p.name_of(1 | (0x8000_0000 << 32)), None, "a number past int32");
        let mut q = p.clone();
        q.imported_numbers = vec![0x8000_0000];
        assert!(Package::read(&q.write().unwrap()).is_err(), "an imported package number past int32");
    }
}
