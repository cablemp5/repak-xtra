//! Textures as the preview kit writes them: the same pixels, from the package's own bytes.

use rayon::prelude::*;

use crate::xtra_preview_json::{no, Assets, Res, Stored, Walk};

/// Red, green, blue, and how opaque.
type Pixel = [u8; 4];

pub(crate) struct Picture {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) pixels: Vec<Pixel>,
    /// one channel, written as a gray PNG
    gray: bool,
}

#[derive(Clone, Copy)]
enum Format {
    Gray,
    Bgra,
    Tiles(usize, fn(&[u8], &mut [Pixel; 16])),
}

impl Format {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "PF_BC7" => Self::Tiles(16, bc7),
            "PF_DXT5" => Self::Tiles(16, bc3),
            "PF_DXT1" => Self::Tiles(8, |b, out| colors(b, out, false)),
            "PF_BC5" => Self::Tiles(16, bc5),
            "PF_BC4" => Self::Tiles(8, bc4),
            "PF_BC6H" => Self::Tiles(16, bc6),
            "PF_B8G8R8A8" => Self::Bgra,
            "PF_G8" => Self::Gray,
            _ => return None,
        })
    }

    fn layout(self) -> (usize, usize) {
        match self { Self::Gray => (1, 1), Self::Bgra => (4, 1), Self::Tiles(block, _) => (block, 4) }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to a byte
fn byte(v: f32) -> u8 {
    (v * 255.0).clamp(0.0, 255.0) as u8
}

/// A half-precision number.
pub(crate) fn half(h: u16) -> f32 {
    let (sign, exp, frac) = (u32::from(h >> 15) << 31, u32::from(h >> 10 & 31), u32::from(h & 1023));
    match exp {
        #[allow(clippy::cast_precision_loss)] // ten bits
        0 => f32::from_bits(sign | (frac as f32 / 16_777_216.0).to_bits()),
        31 => f32::from_bits(sign | 0x7F80_0000 | frac << 13),
        _ => f32::from_bits(sign | (exp + 112) << 23 | frac << 13),
    }
}

fn unpacked(v: u32) -> Pixel {
    let [b, g, r, a] = v.to_le_bytes();
    [r, g, b, a]
}

fn bc7(b: &[u8], out: &mut [Pixel; 16]) {
    let mut all = [0; 16];
    texture2ddecoder::decode_bc7_block(b, &mut all);
    *out = all.map(unpacked);
}

/// A BC6H layout: its number, two groups or one, bits of the first color, bits of each step from it (0: whole colors), and each stored run (which of 12 numbers, bits, place).
type Layout = (u64, bool, u32, [u32; 3], &'static [(usize, u32, u32)]);

#[rustfmt::skip]
const LAYOUTS: [Layout; 14] = [
    (2, true, 11, [5, 4, 4], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 5, 0), (0, 1, 10), (6, 4, 0), (5, 4, 0), (4, 1, 10), (11, 1, 0), (7, 4, 0), (9, 4, 0), (8, 1, 10), (11, 1, 1), (10, 4, 0), (2, 5, 0), (11, 1, 2), (3, 5, 0), (11, 1, 3)]),
    (3, false, 10, [0; 3], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 10, 0), (5, 10, 0), (9, 10, 0)]),
    (6, true, 11, [4, 5, 4], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 4, 0), (0, 1, 10), (7, 1, 4), (6, 4, 0), (5, 5, 0), (4, 1, 10), (7, 4, 0), (9, 4, 0), (8, 1, 10), (11, 1, 1), (10, 4, 0), (2, 4, 0), (11, 1, 0), (11, 1, 2), (3, 4, 0), (6, 1, 4), (11, 1, 3)]),
    (7, false, 11, [9, 9, 9], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 9, 0), (0, 1, 10), (5, 9, 0), (4, 1, 10), (9, 9, 0), (8, 1, 10)]),
    (10, true, 11, [4, 4, 5], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 4, 0), (0, 1, 10), (10, 1, 4), (6, 4, 0), (5, 4, 0), (4, 1, 10), (11, 1, 0), (7, 4, 0), (9, 5, 0), (8, 1, 10), (10, 4, 0), (2, 4, 0), (11, 1, 1), (11, 1, 2), (3, 4, 0), (11, 1, 4), (11, 1, 3)]),
    (11, false, 12, [8, 8, 8], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 8, 0), (0, 1, 11), (0, 1, 10), (5, 8, 0), (4, 1, 11), (4, 1, 10), (9, 8, 0), (8, 1, 11), (8, 1, 10)]),
    (14, true, 9, [5, 5, 5], &[(0, 9, 0), (10, 1, 4), (4, 9, 0), (6, 1, 4), (8, 9, 0), (11, 1, 4), (1, 5, 0), (7, 1, 4), (6, 4, 0), (5, 5, 0), (11, 1, 0), (7, 4, 0), (9, 5, 0), (11, 1, 1), (10, 4, 0), (2, 5, 0), (11, 1, 2), (3, 5, 0), (11, 1, 3)]),
    (15, false, 16, [4, 4, 4], &[(0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 4, 0), (0, 1, 15), (0, 1, 14), (0, 1, 13), (0, 1, 12), (0, 1, 11), (0, 1, 10), (5, 4, 0), (4, 1, 15), (4, 1, 14), (4, 1, 13), (4, 1, 12), (4, 1, 11), (4, 1, 10), (9, 4, 0), (8, 1, 15), (8, 1, 14), (8, 1, 13), (8, 1, 12), (8, 1, 11), (8, 1, 10)]),
    (18, true, 8, [6, 5, 5], &[(0, 8, 0), (7, 1, 4), (10, 1, 4), (4, 8, 0), (11, 1, 2), (6, 1, 4), (8, 8, 0), (11, 1, 3), (11, 1, 4), (1, 6, 0), (6, 4, 0), (5, 5, 0), (11, 1, 0), (7, 4, 0), (9, 5, 0), (11, 1, 1), (10, 4, 0), (2, 6, 0), (3, 6, 0)]),
    (22, true, 8, [5, 6, 5], &[(0, 8, 0), (11, 1, 0), (10, 1, 4), (4, 8, 0), (6, 1, 5), (6, 1, 4), (8, 8, 0), (7, 1, 5), (11, 1, 4), (1, 5, 0), (7, 1, 4), (6, 4, 0), (5, 6, 0), (7, 4, 0), (9, 5, 0), (11, 1, 1), (10, 4, 0), (2, 5, 0), (11, 1, 2), (3, 5, 0), (11, 1, 3)]),
    (26, true, 8, [5, 5, 6], &[(0, 8, 0), (11, 1, 1), (10, 1, 4), (4, 8, 0), (10, 1, 5), (6, 1, 4), (8, 8, 0), (11, 1, 5), (11, 1, 4), (1, 5, 0), (7, 1, 4), (6, 4, 0), (5, 5, 0), (11, 1, 0), (7, 4, 0), (9, 6, 0), (10, 4, 0), (2, 5, 0), (11, 1, 2), (3, 5, 0), (11, 1, 3)]),
    (30, true, 6, [0; 3], &[(0, 6, 0), (7, 1, 4), (11, 1, 0), (11, 1, 1), (10, 1, 4), (4, 6, 0), (6, 1, 5), (10, 1, 5), (11, 1, 2), (6, 1, 4), (8, 6, 0), (7, 1, 5), (11, 1, 3), (11, 1, 5), (11, 1, 4), (1, 6, 0), (6, 4, 0), (5, 6, 0), (7, 4, 0), (9, 6, 0), (10, 4, 0), (2, 6, 0), (3, 6, 0)]),
    (0, true, 10, [5, 5, 5], &[(6, 1, 4), (10, 1, 4), (11, 1, 4), (0, 10, 0), (4, 10, 0), (8, 10, 0), (1, 5, 0), (7, 1, 4), (6, 4, 0), (5, 5, 0), (11, 1, 0), (7, 4, 0), (9, 5, 0), (11, 1, 1), (10, 4, 0), (2, 5, 0), (11, 1, 2), (3, 5, 0), (11, 1, 3)]),
    (1, true, 7, [6, 6, 6], &[(6, 1, 5), (7, 1, 4), (7, 1, 5), (0, 7, 0), (11, 1, 0), (11, 1, 1), (10, 1, 4), (4, 7, 0), (10, 1, 5), (11, 1, 2), (6, 1, 4), (8, 7, 0), (11, 1, 3), (11, 1, 5), (11, 1, 4), (1, 6, 0), (6, 4, 0), (5, 6, 0), (7, 4, 0), (9, 6, 0), (10, 4, 0), (2, 6, 0), (3, 6, 0)]),
];

/// Which of two groups each pixel is in, a bit a pixel, and the second group's pixel with a bit less.
const GROUPS: [(u16, u8); 32] = [
    (0xcccc, 15), (0x8888, 15), (0xeeee, 15), (0xecc8, 15), (0xc880, 15), (0xfeec, 15), (0xfec8, 15), (0xec80, 15),
    (0xc800, 15), (0xffec, 15), (0xfe80, 15), (0xe800, 15), (0xffe8, 15), (0xff00, 15), (0xfff0, 15), (0xf000, 15),
    (0xf710, 15), (0x008e, 2), (0x7100, 8), (0x08ce, 2), (0x008c, 2), (0x7310, 8), (0x3100, 8), (0x8cce, 15),
    (0x088c, 2), (0x3110, 8), (0x6666, 2), (0x366c, 2), (0x17e8, 8), (0x0ff0, 8), (0x718e, 2), (0x399c, 2),
];

/// Not the crate's: it reads an unsigned color of half the range as the brightest there is.
#[allow(clippy::cast_possible_truncation)] // each is cut to the few bits that were asked for
fn bc6(b: &[u8], out: &mut [Pixel; 16]) {
    let mut left = u128::from_le_bytes(std::array::from_fn(|i| b[i]));
    let mut bits = |n: u32| {
        let v = left as u64 & ((1 << n) - 1);
        left >>= n;
        v
    };
    let mut mode = bits(2);
    if mode > 1 {
        mode |= bits(3) << 2;
    }
    *out = [[0, 0, 0, 255]; 16];
    let Some(&(_, two, wide, steps, runs)) = LAYOUTS.iter().find(|l| l.0 == mode) else { return };
    let mut v = [0u64; 12];
    for &(of, n, up) in runs {
        v[of] |= bits(n) << up;
    }
    for i in 0..12 {
        let step = steps[i / 4];
        if i % 4 != 0 && step != 0 {
            let negative = v[i] >> (step - 1) & 1 != 0;
            v[i] = v[i / 4 * 4].wrapping_add(v[i]).wrapping_sub(if negative { 1 << step } else { 0 }) & ((1 << wide) - 1);
        }
    }
    let whole = v.map(|v| match v {
        _ if wide >= 15 => v,
        0 => 0,
        v if v == (1 << wide) - 1 => 0xFFFF,
        v => ((v << 16) + 0x8000) >> wide,
    });
    let (groups, second) = if two { GROUPS[bits(5) as usize] } else { (0, 0) };
    for (i, p) in out.iter_mut().enumerate() {
        let group = usize::from(groups >> i & 1);
        let short = u32::from(i == 0 || (two && i == usize::from(second)));
        let to = if two { [0, 9, 18, 27, 37, 46, 55, 64][bits(3 - short) as usize] } else { [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64][bits(4 - short) as usize] };
        for k in 0..3 {
            let (a, z) = (whole[4 * k + 2 * group], whole[4 * k + 2 * group + 1]);
            p[k] = byte(half((((a * (64 - to) + z * to + 32) >> 6) * 31 >> 6) as u16));
        }
    }
}

/// Two colors and those between them, two bits a pixel. `thirds`: always four, never see-through.
#[allow(clippy::cast_possible_truncation)] // each is a byte
fn colors(b: &[u8], out: &mut [Pixel; 16], thirds: bool) {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let wide = |c: u16| {
        let (r, g, b) = (u32::from(c >> 11), u32::from(c >> 5 & 63), u32::from(c & 31));
        [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
    };
    let (a, z) = (wide(c0), wide(c1));
    let of = |f: &dyn Fn(u32, u32) -> u32| [f(a[0], z[0]) as u8, f(a[1], z[1]) as u8, f(a[2], z[2]) as u8, 255];
    let third = |x: u32, y: u32| ((2 * x + y) * 683) >> 11;
    let all = if thirds || c0 > c1 {
        [of(&|x, _| x), of(&|_, y| y), of(&third), of(&|x, y| third(y, x))]
    } else {
        [of(&|x, _| x), of(&|_, y| y), of(&|x, y| (x + y) >> 1), [0; 4]]
    };
    let picks = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, p) in out.iter_mut().enumerate() {
        *p = all[(picks >> (2 * i) & 3) as usize];
    }
}

/// One channel: two values and those between them, three bits a pixel.
#[allow(clippy::cast_possible_truncation)] // each is a byte
fn ramp(b: &[u8]) -> [u8; 16] {
    let (a, z) = (u32::from(b[0]), u32::from(b[1]));
    let mut all = [b[0], b[1], 0, 0, 0, 0, 0, 255];
    if a > z {
        for i in 1..7 {
            all[i as usize + 1] = (((7 - i) * a + i * z + 3) * 9365 >> 16) as u8;
        }
    } else {
        for i in 1..5 {
            all[i as usize + 1] = (((5 - i) * a + i * z + 2) * 13112 >> 16) as u8;
        }
    }
    let picks = b[2..8].iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
    std::array::from_fn(|i| all[(picks >> (3 * i) & 7) as usize])
}

fn bc3(b: &[u8], out: &mut [Pixel; 16]) {
    colors(&b[8..], out, true);
    for (p, a) in out.iter_mut().zip(ramp(b)) {
        p[3] = a;
    }
}

fn bc4(b: &[u8], out: &mut [Pixel; 16]) {
    *out = ramp(b).map(|r| [r, 0, 0, 255]);
}

fn bc5(b: &[u8], out: &mut [Pixel; 16]) {
    let (r, g) = (ramp(b), ramp(&b[8..]));
    *out = std::array::from_fn(|i| [r[i], g[i], third_side(r[i], g[i]), 255]);
}

/// A normal's third side, from the other two.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)] // the kit's own rounding
fn third_side(r: u8, g: u8) -> u8 {
    let part = |v: u8| i32::from(v) * (255 - i32::from(v));
    let z = (4 * (part(r) + part(g)) - 65025).max(0);
    let s = ((z * 16130 + 9999) as f32).sqrt() as i32;
    ((((s << 8) + s) >> 16) + 128) as u8
}

/// The most pixels of a picture: 8192 by 8192.
const MOST: usize = 1 << 26;

/// The largest picture of a package's texture that is there.
pub(crate) fn picture(of: &Assets, path: &str) -> Res<Picture> {
    let package = of.files.package(path).ok_or("not there")?;
    let mut w = Walk::new(of, &package)?;
    let of_class = |class: &str| (0..w.pkg.exports.len()).filter(|i| of.class(&w.me, *i).is_ok_and(|c| c == class)).collect::<Vec<_>>();
    let (flat, cubes) = (of_class("Texture2D"), of_class("TextureCube"));
    let cube = flat.is_empty();
    let &[one] = &(if cube { cubes } else { flat })[..] else {
        return no(format!("not one plain texture but {:?}", (0..w.pkg.exports.len()).map(|i| of.class(&w.me, i)).collect::<Res<Vec<_>>>()?));
    };
    w.own(one, &mut String::new())?;
    // twice what was stripped, cooked, and, only said of a flat one, its mips with it
    if w.take(8)? != [1, 0, 1, 0, 1, 0, 0, 0] || (!cube && w.take(4)? != [1, 0, 0, 0]) {
        return no("a texture that is not cooked");
    }
    let format = w.name()?;
    let decoder = Format::of(&format).ok_or_else(|| format!("the pixel format {format}"))?;
    let (block, side) = decoder.layout();
    w.take(8 + 16 + 8)?;
    let packed = w.u32()?;
    let sides = if cube { 6 } else { 1 };
    if packed & 0x3FFF_FFFF != sides {
        return no("a texture of more than one side");
    }
    if cube && !["PF_BC6H", "PF_BC7", "PF_DXT5", "PF_DXT1"].contains(&&*format) {
        return no(format!("a cube in {format}"));
    }
    if packed & 0x4000_0000 != 0 {
        w.take(8)?;
    }
    w.string()?;
    w.take(4)?;
    for _ in 0..w.count()? {
        let stored = w.stored()?;
        let empty = matches!(&stored, Stored::Here([]) | Stored::Beside { len: 0, .. });
        let chunk = w.chunk;
        let (wide, high, deep) = (w.u32()? as usize, w.u32()? as usize, w.u32()?);
        let Some(data) = Some(stored).filter(|_| !empty).map_or(Ok(None), |s| s.bytes(of, &chunk))? else { continue };
        if (deep != 1 && deep != sides) || wide == 0 || high == 0 || wide > MOST || high > MOST || wide * high * sides as usize > MOST || (cube && (high % side != 0 || wide != high)) || data.len() != wide.div_ceil(side) * high.div_ceil(side) * block * sides as usize {
            return no("a picture's size");
        }
        if cube {
            return Ok(around(&unblocked(&data, wide, high * 6, decoder), wide, high * 6));
        }
        return Ok(Picture { w: wide, h: high, pixels: unblocked(&data, wide, high, decoder), gray: matches!(decoder, Format::Gray) });
    }
    no("a texture without a picture")
}

/// A cube's six sides, one below the other, as one picture of all there is to see around: the kit's own steps.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)] // whole pixels within the picture
fn around(sides: &[Pixel], w: usize, h: usize) -> Picture {
    use std::f64::consts::PI;
    const EDGE: f64 = 0.005_f32 as f64;
    let (wide, high) = ((12f64.sqrt() * w as f64) as usize, (3f64.sqrt() * w as f64) as usize);
    let at = |x: usize, y: usize| sides.get(y * w + x).copied().unwrap_or_default().map(|v| f32::from(v) / 255.0);
    let columns: Vec<_> = (0..wide).map(|i| {
        let round = i as f64 / wide as f64 * 2.0 * PI;
        (round.sin(), round.cos())
    }).collect();
    let one = |(sin, cos): (f64, f64), (down, y): (f64, f64)| -> Pixel {
        let (x, z) = (-(sin * down), -(cos * down));
        let far = x.abs().max(y.abs()).max(z.abs());
        let (x, y, z) = (x / far, y / far, z / far);
        #[allow(clippy::float_cmp)] // the longest divided by itself
        let (side, u, v) = if x == 1.0 {
            (0.0, (y + 1.0) / 2.0, (z + 1.0) / 2.0)
        } else if x == -1.0 {
            (1.0, (1.0 - y) / 2.0, (z + 1.0) / 2.0)
        } else if z == -1.0 {
            (2.0, (x + 1.0) / 2.0, (1.0 - y) / 2.0)
        } else if z == 1.0 {
            (3.0, (x + 1.0) / 2.0, (y + 1.0) / 2.0)
        } else if y == 1.0 {
            (5.0, (1.0 - x) / 2.0, (z + 1.0) / 2.0)
        } else {
            (4.0, (x + 1.0) / 2.0, (z + 1.0) / 2.0)
        };
        let v = (v + side) / 6.0;
        let (px, py) = (u * w as f64, v * h as f64);
        if u <= EDGE || u >= f64::from(1.0 - 0.005_f32) || (0..=6).any(|i| (v - f64::from(i) / 6.0).abs() <= EDGE) {
            return at(px as usize, py as usize).map(byte);
        }
        let (x0, y0) = ((px as usize).min(w - 1), (py as usize).min(h - 1));
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (a, b) = (px - x0 as f64, py - y0 as f64);
        let (c00, c01, c10, c11) = (at(x0, y0), at(x0, y1), at(x1, y0), at(x1, y1));
        std::array::from_fn(|k| {
            let [c00, c01, c10, c11] = [c00, c01, c10, c11].map(|c| f64::from(c[k]));
            byte((c00 * (1.0 - a) * (1.0 - b) + c01 * (1.0 - a) * b + c10 * a * (1.0 - b) + c11 * a * b) as f32)
        })
    };
    let mut pixels = vec![[0; 4]; wide * high];
    pixels.par_chunks_mut(wide).enumerate().for_each(|(j, row)| {
        let down = (1.0 - j as f64 / high as f64) * PI;
        let angles = (down.sin(), down.cos());
        for (p, &column) in row.iter_mut().zip(&columns) { *p = one(column, angles); }
    });
    Picture { w: wide, h: high, pixels, gray: false }
}

fn unblocked(data: &[u8], w: usize, h: usize, format: Format) -> Vec<Pixel> {
    let (block, read) = match format {
        Format::Gray => return data.par_iter().map(|&g| [g, g, g, 255]).collect(),
        Format::Bgra => return data.as_chunks::<4>().0.par_iter().map(|&[b, g, r, a]| [r, g, b, a]).collect(),
        Format::Tiles(block, read) => (block, read),
    };
    let mut out = vec![[0; 4]; w * h];
    out.par_chunks_mut(w * 4).zip(data.par_chunks(w.div_ceil(4) * block)).for_each(|(rows, blocks)| {
        let mut pixels = [[0; 4]; 16];
        for (n, b) in blocks.chunks_exact(block).enumerate() {
            read(b, &mut pixels);
            let strips = pixels.as_chunks::<4>().0;
            for (row, strip) in rows.chunks_exact_mut(w).zip(strips) {
                let dest = &mut row[n * 4..];
                if let Some(full) = dest.get_mut(..4) {
                    full.copy_from_slice(strip);
                } else {
                    dest.copy_from_slice(&strip[..dest.len()]);
                }
            }
        }
    });
    out
}

impl Picture {
    pub(crate) fn png(&self) -> Res<Vec<u8>> {
        let mut out = Vec::new();
        #[allow(clippy::cast_possible_truncation)] // at most 16384
        let mut png = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        png.set_color(if self.gray { png::ColorType::Grayscale } else { png::ColorType::Rgba });
        png.set_compression(png::Compression::Fast);
        let gray: Vec<u8>;
        let data = if self.gray {
            gray = self.pixels.iter().map(|p| p[0]).collect();
            &gray[..]
        } else {
            self.pixels.as_flattened()
        };
        let mut png = png.write_header().map_err(|e| e.to_string())?;
        png.write_image_data(data).and_then(|()| png.finish()).map_err(|e| e.to_string())?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// What a PNG shows, and how it is stored.
    fn shown(b: &[u8]) -> (usize, usize, Vec<Pixel>, String) {
        let mut d = png::Decoder::new(b);
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().unwrap();
        let mut all = vec![0; r.output_buffer_size()];
        let i = r.next_frame(&mut all).unwrap();
        let n = i.color_type.samples();
        let pixels = all[..i.buffer_size()]
            .chunks_exact(n)
            .map(|p| match n {
                1 => [p[0], p[0], p[0], 255],
                2 => [p[0], p[0], p[0], p[1]],
                3 => [p[0], p[1], p[2], 255],
                _ => [p[0], p[1], p[2], p[3]],
            })
            .collect();
        (i.width as usize, i.height as usize, pixels, format!("{:?}", i.color_type))
    }

    /// The same variables as the test of the JSON.
    #[test]
    #[ignore = "needs the game's files and the kit's answers"]
    fn textures_the_same_as_the_kit() {
        let mut all = BTreeMap::<String, (usize, String)>::new();
        let var = |n: &str| std::path::PathBuf::from(std::env::var(n).unwrap());
        let bare = crate::xtra_preview_json::tests::assets(&var("RX_PAKS"), &var("RX_USMAP"), &[]);
        crate::xtra_preview_json::tests::each_kind("png", &mut |of, path, kit| {
            let kit = shown(&std::fs::read(kit).unwrap());
            // a run also asks for some of the game's own, which it wrote over a mod's
            if picture(&bare, path).is_ok_and(|p| shown(&p.png().unwrap()) == kit) {
                all.entry("the same".into()).or_insert((0, path.to_string())).0 += 1;
                return;
            }
            let said = match picture(of, path) {
                Err(e) => {
                    crate::xtra_preview_json::tests::kept(of, path);
                    format!("error {e}")
                }
                Ok(p) => {
                    let ours = shown(&p.png().unwrap());
                    let most = ours.2.iter().zip(&kit.2).map(|(a, b)| (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap()).max();
                    let n = ours.2.iter().zip(&kit.2).filter(|(a, b)| a != b).count();
                    if (ours.0, ours.1, &ours.3) != (kit.0, kit.1, &kit.3) {
                        format!("size or kind {}x{} {} | {}x{} {}", ours.0, ours.1, ours.3, kit.0, kit.1, kit.3)
                    } else if n > 0 {
                        format!("off by {most:?}")
                    } else {
                        "the same".into()
                    }
                }
            };
            all.entry(said).or_insert((0, path.to_string())).0 += 1;
        });
        for (said, (n, first)) in &all {
            println!("{n} x {said}: {first}");
        }
        assert!(all.len() == 1 && all.contains_key("the same"));
    }

    #[test]
    fn blocks_as_the_kit_reads_them() {
        let mut out = [[0; 4]; 16];
        // red over blue, one pixel of each of the four
        colors(&[0, 0xF8, 0x1F, 0, 0b1110_0100, 0, 0, 0], &mut out, false);
        assert_eq!(out[..4], [[255, 0, 0, 255], [0, 0, 255, 255], [170, 0, 85, 255], [85, 0, 170, 255]]);
        colors(&[0x1F, 0, 0, 0xF8, 0b1110_0100, 0, 0, 0], &mut out, false);
        assert_eq!(out[2..4], [[127, 0, 127, 255], [0; 4]]);
        assert_eq!(ramp(&[255, 0, 0b10_001_000, 0b110, 0, 0, 0, 0])[..4], [255, 0, 219, 182]);
        // half the range is not the brightest: what lies between it and black stays dark
        bc6(&(3u128 | 512 << 5 | 8 << 68).to_le_bytes(), &mut out);
        assert_eq!(out[..2], [[255, 0, 0, 255], [1, 0, 0, 255]]);
        assert_eq!(third_side(128, 128), 254);
        assert_eq!([half(0x3C00), half(0xC000), half(1)], [1.0, -2.0, 1.0 / 16_777_216.0]);
        assert_eq!(unblocked(&[1, 2, 3, 4, 5, 6], 3, 2, Format::Gray)[4], [5, 5, 5, 255]);
        assert_eq!(unblocked(&[1, 2, 3, 4], 1, 1, Format::Bgra), [[3, 2, 1, 4]]);
        let edge = unblocked(&[1, 2, 3, 4], 5, 6, Format::Tiles(1, |b, pixels| pixels.fill([b[0]; 4])));
        assert_eq!([edge[0], edge[4], edge[25], edge[29]], [[1; 4], [2; 4], [3; 4], [4; 4]]);
    }
}
