//! A character's mesh as the preview kit writes it: a glb with the same points, bones, weights, and material names.

use std::collections::HashMap;

use rayon::prelude::*;
use serde_json::json;

use crate::xtra_preview_json::{no, Assets, Res, Stored, Walk, BEFORE_MATERIALS};
use crate::xtra_preview_texture::half;

/// The bytes of a mesh, read in turn.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let (b, rest) = self.0.split_at_checked(n).ok_or("a mesh that ends early")?;
        self.0 = rest;
        Ok(b)
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> Res<i16> {
        self.take(2).map(|b| i16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Res<u32> {
        self.take(4).map(|b| u32_at(b, 0))
    }
    /// A count of things that take at least a byte each.
    fn count(&mut self) -> Res<usize> {
        Some(self.u32()? as usize).filter(|n| *n <= self.0.len()).ok_or_else(|| "a mesh's count".into())
    }
    fn flag(&mut self) -> Res<bool> {
        match self.u32()? {
            n @ 0..=1 => Ok(n == 1),
            _ => no("a mesh's flag"),
        }
    }
    fn many(&mut self, each: usize) -> Res<&'a [u8]> {
        let n = self.count()?;
        self.take(n.checked_mul(each).ok_or("a mesh's count")?)
    }
    /// A list that says how long each of its things is, and that.
    fn sized(&mut self) -> Res<(usize, &'a [u8])> {
        let each = self.u32()? as usize;
        Ok((each, self.many(each)?))
    }
    fn sized_as(&mut self, each: usize) -> Res<&'a [u8]> {
        self.sized().and_then(|(e, b)| if e == each || b.is_empty() { Ok(b) } else { no("a mesh's list of odd things") })
    }
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[2 * i], b[2 * i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])
}
fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_bits(u32_at(b, i))
}

struct Bone {
    name: String,
    parent: Option<usize>,
    /// in the engine's axes and centimeters, relative to its parent
    turn: [f64; 4],
    place: [f64; 3],
    size: [f64; 3],
}

impl Bone {
    /// Its turn, place, and size in the glb's axes and meters.
    #[allow(clippy::cast_possible_truncation)] // a glb keeps floats
    fn stands(&self) -> ([f32; 4], [f32; 3], [f32; 3]) {
        let ([x, y, z, w], [px, py, pz], [sx, sy, sz]) = (self.turn.map(|v| v as f32), self.place.map(|v| v as f32), self.size.map(|v| v as f32));
        ([x, z, y, -w], [px, pz, py].map(|v| v * 0.01), [sx, sz, sy])
    }
}

struct Section {
    material: usize,
    from: usize,
    triangles: usize,
    first: usize,
    points: usize,
    bones: Vec<u16>,
    shown: bool,
}

impl Section {
    fn read(b: &mut Bytes) -> Res<Section> {
        let class = b.take(2)?[1];
        let material = usize::try_from(b.i16()?).map_err(|e| e.to_string())?;
        let (from, triangles) = (b.u32()? as usize, b.u32()? as usize);
        // tangents made anew, by which color, a shadow, and seen by rays
        b.take(4 + 1 + 4 + 4)?;
        let first = b.u32()? as usize;
        for _ in 0..b.count()? {
            b.many(64)?;
        }
        let bones = b.many(2)?.chunks_exact(2).map(|c| u16_at(c, 0)).collect();
        let points = b.u32()? as usize;
        // the most bones of a point, and its cloth
        b.take(4 + 2 + 20)?;
        if class & 1 == 0 {
            b.many(4)?;
            b.many(8)?;
        }
        Ok(Section { material, from, triangles, first, points, bones, shown: !b.flag()? })
    }
}

/// The first level of detail's data, each as it is stored.
struct Data<'a> {
    wide: bool,
    corners: &'a [u8],
    places: &'a [u8],
    /// bytes of a tangent and a normal
    tangent: usize,
    tangents: &'a [u8],
    maps: usize,
    full: bool,
    uvs: &'a [u8],
    skin: Skin<'a>,
    colors: &'a [u8],
}

struct Skin<'a> {
    variable: bool,
    most: usize,
    wide_bones: bool,
    wide_weights: bool,
    data: &'a [u8],
    /// where each point's are, when their number varies
    at: &'a [u8],
}

impl<'a> Data<'a> {
    fn read(b: &mut Bytes<'a>, colored: bool) -> Res<Data<'a>> {
        b.take(2)?;
        let wide = match b.u8()? {
            2 => false,
            4 => true,
            _ => return no("a mesh's corners"),
        };
        let corners = b.sized_as(if wide { 4 } else { 2 })?;
        b.take(8)?;
        let places = b.sized_as(12)?;
        b.take(2)?;
        let (maps, n) = (b.u32()? as usize, b.u32()? as usize);
        let (full, fine) = (b.flag()?, b.flag()?);
        let tangent = if fine { 16 } else { 8 };
        let tangents = b.sized().map(|t| t.1)?;
        let uvs = b.sized().map(|t| t.1)?;
        b.take(2)?;
        let (variable, most) = (b.flag()?, b.u32()? as usize);
        b.take(8)?;
        let (wide_bones, wide_weights) = (b.flag()?, b.flag()?);
        let data = b.sized_as(1)?;
        b.take(2 + 4)?;
        let at = b.sized_as(4)?;
        let colors = if colored {
            b.take(2 + 8)?;
            b.sized_as(4)?
        } else {
            &[]
        };
        let skin = Skin { variable, most, wide_bones, wide_weights, data, at };
        let whole = |b: &[u8], each: usize| Some(b.len()) == n.checked_mul(each);
        if !whole(places, 12) || !whole(tangents, tangent) || !(1..=8).contains(&maps) || !whole(uvs, maps * if full { 8 } else { 4 }) || !(colors.is_empty() || whole(colors, 4)) || !(!variable || whole(at, 4)) {
            return no("a mesh whose lists are of different lengths");
        }
        Ok(Data { wide, corners, places, tangent, tangents, maps, full, uvs, skin, colors })
    }

    fn corner(&self, i: usize) -> usize {
        if self.wide { u32_at(self.corners, i) as usize } else { usize::from(u16_at(self.corners, i)) }
    }

    /// A stored direction.
    fn way(&self, i: usize, second: bool) -> [f32; 4] {
        let all = &self.tangents[i * self.tangent..(i + 1) * self.tangent];
        let one = &all[if second { self.tangent / 2 } else { 0 }..];
        std::array::from_fn(|k| if self.tangent == 8 { f32::from(one[k] ^ 0x80) / 127.5 - 1.0 } else { (f32::from(u16_at(one, k) ^ 0x8000) - 32767.5) / 32767.5 })
    }
}

/// A point as it is stored in the glb: place, normal, tangent, color, eight texture places, four bones and their weights.
const POINT: usize = 132;
type Point = [u8; POINT];

// The sums below add up in the order the kit's do, so every number comes out the same to its last bit.

fn over<const N: usize>(v: [f32; N], by: f32) -> [f32; N] {
    v.map(|v| v / by)
}

/// As the kit makes a tangent one long: with its side counted in first, then without.
fn unit(v: [f32; 3]) -> [f32; 3] {
    let v = over(v, ((v[0] * v[0] + v[1] * v[1]) + (v[2] * v[2] + 1.0)).sqrt());
    over(v, (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())
}

/// A point of a section.
fn point(d: &Data, s: &Section, i: usize) -> Res<Point> {
    let mut out = [0; POINT];
    let mut at = 0;
    let mut put = |b: &[u8]| {
        out[at..at + b.len()].copy_from_slice(b);
        at += b.len();
    };
    // the same nothing, whatever its sign
    let float = |v: f32| (v + 0.0).to_le_bytes();
    for k in [0, 2, 1] {
        put(&float(f32_at(d.places, 3 * i + k) * 0.01));
    }
    let n = d.way(i, true);
    let long = n[0] * n[0] + n[2] * n[2] + n[1] * n[1];
    let by = if long > 1e-8 { crate::xtra_preview_anim::quick(long) } else { 1.0 };
    for k in [0, 2, 1] {
        put(&float(n[k] * by));
    }
    let t = d.way(i, false);
    for v in unit([t[0], t[2], t[1]]) {
        put(&float(v));
    }
    put(&float(if t[3] < 0.0 { -1.0 } else { 1.0 }));
    put(&if d.colors.is_empty() { [255; 4] } else { [2, 1, 0, 3].map(|k| d.colors[4 * i + k]) });
    for k in 0..16 {
        let j = i * 2 * d.maps + k;
        put(&float(if k >= 2 * d.maps { 0.0 } else if d.full { f32_at(d.uvs, j) } else { half(u16_at(d.uvs, j)) }));
    }
    let bones = held(&d.skin, s, i)?;
    for k in 0..4 {
        put(&bones.get(k).map_or(0, |b| b.0).to_le_bytes());
    }
    for k in 0..4 {
        put(&float(bones.get(k).map_or(0.0, |b| b.1)));
    }
    Ok(out)
}

/// The four that weigh most, made to weigh 1 together.
fn heaviest(mut all: Vec<(u16, f32)>) -> Vec<(u16, f32)> {
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.truncate(4);
    let w = |i: usize| all.get(i).map_or(0.0, |b| b.1);
    let sum = (w(0) + w(1)) + (w(2) + w(3));
    if sum != 0.0 && sum != 1.0 {
        for b in &mut all {
            b.1 /= sum;
        }
    }
    all
}

/// The four bones that hold a point most, and how much each does.
fn held(skin: &Skin, s: &Section, i: usize) -> Res<Vec<(u16, f32)>> {
    let short = || "a point whose bones are not there".to_string();
    let (bone, weight) = (1 + usize::from(skin.wide_bones), 1 + usize::from(skin.wide_weights));
    let (from, n) = if skin.variable {
        let v = u32_at(skin.at, i) as usize;
        (v >> 8, v & 255)
    } else {
        let n = if skin.most > 4 { 8 } else { 4 };
        (i * n * (bone + weight), n)
    };
    let b = skin.data.get(from..from + n * (bone + weight)).ok_or_else(short)?;
    let (bones, weights) = b.split_at(n * bone);
    let mut all = Vec::with_capacity(n);
    for k in 0..n {
        let w = if skin.wide_weights { f32::from(u16_at(weights, k)) * (1.0 / 65535.0) } else { f32::from(weights[k]) * (1.0 / 255.0) };
        if w > 0.0 {
            let b = if skin.wide_bones { usize::from(u16_at(bones, k)) } else { usize::from(bones[k]) };
            all.push((*s.bones.get(b).ok_or_else(short)?, w));
        }
    }
    if all.len() == 1 && all[0].1 == 1.0 {
        return Ok(all);
    }
    let mut one: Vec<(u16, f32)> = Vec::with_capacity(n);
    for (bone, w) in all {
        match one.iter_mut().find(|b| b.0 == bone) {
            Some(had) => had.1 += w,
            None => one.push((bone, w)),
        }
    }
    let mut all = heaviest(one);
    let sum: f32 = all.iter().map(|b| b.1).sum();
    if sum != 1.0 {
        for b in &mut all {
            b.1 *= 1.0 / sum;
        }
    }
    all = heaviest(all);
    Ok(all)
}

/// A section's points, each once, and its triangles by them.
struct Part {
    material: usize,
    points: Vec<Point>,
    corners: Vec<u32>,
}

/// Many parts of the same points could ask for more memory than there is. A few may share them.
fn apart(d: &Data, sections: &[Section]) -> Res<()> {
    const SHARED: usize = 4;
    let sum = |of: fn(&Section) -> usize| sections.iter().filter(|s| s.shown).map(of).fold(0, usize::saturating_add);
    let (points, corners) = (d.places.len() / 12, d.corners.len() / if d.wide { 4 } else { 2 });
    if sum(|s| s.points) > points * SHARED || sum(|s| s.triangles.saturating_mul(3)) > corners * SHARED {
        return no("parts of a mesh that share their points");
    }
    Ok(())
}

#[allow(clippy::cast_possible_truncation)] // fewer points than corners, which a u32 counts
fn part(d: &Data, s: &Section) -> Res<Part> {
    let (each, places) = (if d.wide { 4 } else { 2 }, d.places.len() / 12);
    if s.from.checked_add(s.triangles * 3).is_none_or(|to| to > d.corners.len() / each) || s.first + s.points > places {
        return no("a part of a mesh that is not there");
    }
    let mut out = Part { material: s.material, points: Vec::new(), corners: Vec::with_capacity(s.triangles * 3) };
    let (mut seen, mut had) = (HashMap::<Point, u32>::new(), vec![u32::MAX; s.points]);
    for t in 0..s.triangles {
        let mut three: [usize; 3] = std::array::from_fn(|k| d.corner(s.from + 3 * t + k));
        // two corners in one place: the kit leaves the triangle out, and its points with it
        if three.iter().any(|i| *i >= places) {
            return no("a triangle of points that are not there");
        }
        let [a, b, c] = three.map(|i| [0, 1, 2].map(|k| f32_at(&d.places[i * 12..], k) * 0.01));
        if a == b || b == c || a == c {
            continue;
        }
        for c in &mut three {
            let i = *c;
            let slot = i.checked_sub(s.first).and_then(|i| had.get_mut(i)).ok_or("a triangle of another part's points")?;
            if *slot == u32::MAX {
                let p = point(d, s, i)?;
                let next = out.points.len() as u32;
                *slot = *seen.entry(p).or_insert(next);
                if *slot == next {
                    out.points.push(p);
                }
            }
            *c = *slot as usize;
        }
        out.corners.extend(three.map(|c| c as u32));
    }
    Ok(out)
}

/// The glb of a package's character mesh.
pub(crate) fn glb(of: &Assets, path: &str) -> Res<Vec<u8>> {
    let package = of.files.package(path).ok_or("not there")?;
    let mut w = Walk::new(of, &package)?;
    let ours = (0..w.pkg.exports.len()).filter(|i| of.class(&w.me, *i).is_ok_and(|c| c == "SkeletalMesh")).collect::<Vec<_>>();
    let &[one] = &ours[..] else { return no("not one character mesh") };
    let name = w.pkg.exports[one].name.clone();
    let mut props = String::new();
    w.own(one, &mut props)?;
    w.take(BEFORE_MATERIALS)?;
    let mut materials = Vec::new();
    for (_, t) in w.materials()? {
        // one without a material goes by a name that is not in a cooked package
        materials.push(if t == crate::xtra_asset_read::Target::None { "None".into() } else { of.find(&w.me, t)?.and_then(|f| f.names.last().cloned()).unwrap_or_else(|| "None".into()) });
    }
    let bones = skeleton(&mut w)?;
    let mut b = Bytes(w.rest());
    if !b.flag()? || b.u32()? == 0 {
        return no("a mesh that is not cooked");
    }
    b.take(2)?;
    if b.flag()? {
        return no("a mesh whose first level is left out");
    }
    let inlined = b.flag()?;
    b.many(2)?;
    let mut sections = (0..b.count()?).map(|_| Section::read(&mut b)).collect::<Res<Vec<_>>>()?;
    b.many(2)?;
    b.take(4)?;
    let props: serde_json::Value = serde_json::from_str(&props).map_err(|e| e.to_string())?;
    let beside;
    let mut data = if inlined {
        b
    } else {
        w.take(w.rest().len() - b.0.len())?;
        let Stored::Beside { kind, from, len } = w.stored()? else { return no("a mesh's data in two places") };
        beside = Stored::Beside { kind, from, len }.bytes(of, &w.chunk)?.ok_or("a mesh whose data is not there")?;
        Bytes(&beside)
    };
    let data = Data::read(&mut data, props["bHasVertexColors"] == true)?;
    // a level can name other materials for its parts
    let others = props["LODInfo"][0]["LODMaterialMap"].as_array().map_or(&[][..], Vec::as_slice);
    for (i, s) in sections.iter_mut().enumerate() {
        let other = others.get(i).and_then(serde_json::Value::as_u64).and_then(|m| usize::try_from(m).ok()).filter(|m| *m < materials.len());
        s.material = other.unwrap_or(s.material).min(materials.len().saturating_sub(1));
    }
    if materials.is_empty() || sections.iter().flat_map(|s| &s.bones).any(|b| usize::from(*b) >= bones.len()) {
        return no("a mesh with no materials, or with bones it does not have");
    }
    apart(&data, &sections)?;
    let parts = sections.par_iter().filter(|s| s.shown).map(|s| part(&data, s)).filter(|p| p.as_ref().map_or(true, |p| !p.corners.is_empty())).collect::<Res<Vec<_>>>()?;
    if parts.is_empty() {
        return no("an empty mesh");
    }
    Ok(written(&name, &materials, &bones, &parts))
}

fn skeleton(w: &mut Walk) -> Res<Vec<Bone>> {
    let mut names = Vec::new();
    for i in 0..w.count()? {
        let (name, parent) = (w.name()?, w.i32()?);
        let parent = usize::try_from(parent).ok();
        if parent.is_some_and(|p| p >= i) {
            return no("a bone before its parent");
        }
        names.push((name, parent));
    }
    if w.count()? != names.len() {
        return no("bones without a place");
    }
    let bones = names
        .into_iter()
        .map(|(name, parent)| {
            let b = w.take(80)?;
            let v: [f64; 10] = std::array::from_fn(|i| f64::from_le_bytes(std::array::from_fn(|k| b[8 * i + k])));
            Ok(Bone { name, parent, turn: [v[0], v[1], v[2], v[3]], place: [v[4], v[5], v[6]], size: [v[7], v[8], v[9]] })
        })
        .collect::<Res<_>>()?;
    let n = w.count()?;
    w.take(n * 12)?;
    Ok(bones)
}

/// How a thing scales and turns, a row for each way, then where it is.
type Matrix = [[f64; 3]; 4];

fn matrix([x, y, z, w]: [f64; 4], at: [f64; 3], size: [f64; 3]) -> Matrix {
    let turn = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (z * x - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (z * z + x * x), 2.0 * (y * z + x * w)],
        [2.0 * (z * x + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (y * y + x * x)],
    ];
    [turn[0].map(|v| size[0] * v), turn[1].map(|v| size[1] * v), turn[2].map(|v| size[2] * v), at]
}

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + if r == 3 { b[3][c] } else { 0.0 }))
}

/// None: flat, so there is no way back.
fn undone([[a, b, c], [e, f, g], [i, j, k], [m, n, o]]: &Matrix) -> Option<Matrix> {
    let (jo_kn, io_km, in_jm) = (j * o - k * n, i * o - k * m, i * n - j * m);
    let (one, two, three) = (f * k - g * j, -(e * k - g * i), e * j - f * i);
    let size = a * one + b * two + c * three;
    let by = 1.0 / size;
    (size != 0.0).then(|| {
        [
            [one * by, -(b * k - c * j) * by, (b * g - c * f) * by],
            [two * by, (a * k - c * i) * by, -(a * g - c * e) * by],
            [three * by, -(a * j - b * i) * by, (a * f - b * e) * by],
            [
                -(e * jo_kn - f * io_km + g * in_jm) * by,
                (a * jo_kn - b * io_km + c * in_jm) * by,
                -(a * (f * o - g * n) - b * (e * o - g * m) + c * (e * n - f * m)) * by,
            ],
        ]
    })
}

/// A number as short as a float can be written, so it reads as the same one everywhere.
fn short(v: f32) -> f64 {
    (v + 0.0).to_string().parse().unwrap_or(f64::from(v))
}

#[allow(clippy::cast_possible_truncation)] // a glb keeps floats, and its lengths in 32 bits
fn written(name: &str, materials: &[String], bones: &[Bone], parts: &[Part]) -> Vec<u8> {
    let mut nodes = vec![json!({"name": format!("{name}.ao")})];
    let (mut joint, mut world) = (vec![0; bones.len()], Vec::<Matrix>::new());
    let mut children = vec![Vec::new(); bones.len()];
    let mut roots = Vec::new();
    for (i, b) in bones.iter().enumerate() {
        let (turn, at, size) = b.stands();
        let own = matrix(turn.map(f64::from), at.map(f64::from), size.map(f64::from));
        world.push(b.parent.map_or(own, |p| times(&own, &world[p])));
        b.parent.map_or(&mut roots, |p| &mut children[p]).push(i);
    }
    // each bone's children come after it, the last first
    let mut todo = Vec::new();
    for root in roots {
        todo.push(root);
        while let Some(i) = todo.pop() {
            let b = &bones[i];
            joint[i] = nodes.len();
            let mut node = json!({"name": b.name});
            let (turn, at, size) = b.stands();
            let mut put = |k: &str, v: &[f32], usual: &[f32]| {
                if v != usual {
                    node[k] = v.iter().map(|v| short(*v)).collect();
                }
            };
            put("rotation", &turn, &[0.0, 0.0, 0.0, 1.0]);
            put("translation", &at, &[0.0; 3]);
            put("scale", &size, &[1.0; 3]);
            nodes.push(node);
            todo.extend(&children[i]);
        }
    }
    for (i, b) in bones.iter().enumerate().rev() {
        let parent = b.parent.map_or(0, |p| joint[p]);
        let list = &mut nodes[parent];
        if list.get("children").is_none() {
            list["children"] = json!([]);
        }
        if let Some(all) = list["children"].as_array_mut() {
            all.push(json!(joint[i]));
        }
    }
    nodes.push(json!({"mesh": 0, "skin": 0}));

    let points: usize = parts.iter().map(|p| p.points.len()).sum();
    let corners: usize = parts.iter().map(|p| p.corners.len()).sum();
    let mut bin = Vec::with_capacity(points * POINT + corners * 4 + bones.len() * 64);
    for p in parts {
        bin.extend_from_slice(p.points.as_flattened());
    }
    for p in parts {
        bin.extend(p.corners.iter().flat_map(|c| c.to_le_bytes()));
    }
    for m in &world {
        // a bone flattened to nothing hides what it holds either way
        for (r, row) in undone(m).unwrap_or([[0.0; 3]; 4]).iter().enumerate() {
            for v in row {
                bin.extend((*v as f32).to_le_bytes());
            }
            bin.extend((if r == 3 { 1f32 } else { 0.0 }).to_le_bytes());
        }
    }

    let mut used: Vec<&str> = Vec::new();
    let (mut accessors, mut primitives) = (Vec::new(), Vec::new());
    let (mut from, mut first) = (0, 0);
    for p in parts {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for q in &p.points {
            for k in 0..3 {
                let v = f32_at(q, k);
                (low[k], high[k]) = (low[k].min(v), high[k].max(v));
            }
        }
        let mut attributes = serde_json::Map::new();
        let mut at = 0;
        let maps = (0..8).map(|i| (format!("TEXCOORD_{i}"), 5126, "VEC2", 8));
        let fixed = |all: &[(&str, i32, &'static str, usize)]| all.iter().map(|(n, t, k, l)| ((*n).to_string(), *t, *k, *l)).collect::<Vec<_>>();
        let before = fixed(&[("POSITION", 5126, "VEC3", 12), ("NORMAL", 5126, "VEC3", 12), ("TANGENT", 5126, "VEC4", 16), ("COLOR_0", 5121, "VEC4", 4)]);
        for (n, t, kind, len) in before.into_iter().chain(maps).chain(fixed(&[("JOINTS_0", 5123, "VEC4", 8), ("WEIGHTS_0", 5126, "VEC4", 16)])) {
            let mut a = json!({"bufferView": 0, "byteOffset": from + at, "componentType": t, "count": p.points.len(), "type": kind});
            if n == "POSITION" {
                (a["min"], a["max"]) = (json!(low.map(short)), json!(high.map(short)));
            }
            if t == 5121 {
                a["normalized"] = json!(true);
            }
            attributes.insert(n, json!(accessors.len()));
            accessors.push(a);
            at += len;
        }
        let material = materials[p.material].as_str();
        let place = used.iter().position(|m| *m == material).unwrap_or_else(|| {
            used.push(material);
            used.len() - 1
        });
        primitives.push(json!({"attributes": attributes, "indices": accessors.len(), "material": place}));
        accessors.push(json!({"bufferView": 1, "byteOffset": first, "componentType": 5125, "count": p.corners.len(), "type": "SCALAR"}));
        from += p.points.len() * POINT;
        first += p.corners.len() * 4;
    }
    let skin = accessors.len();
    accessors.push(json!({"bufferView": 2, "componentType": 5126, "count": bones.len(), "type": "MAT4"}));
    let (a, b) = (points * POINT, corners * 4);
    let mut text = json!({
        "asset": {"generator": "repakxtra", "version": "2.0"},
        "accessors": accessors,
        "bufferViews": [
            {"buffer": 0, "byteLength": a, "byteStride": POINT, "target": 34962},
            {"buffer": 0, "byteOffset": a, "byteLength": b, "target": 34963},
            {"buffer": 0, "byteOffset": a + b, "byteLength": bones.len() * 64},
        ],
        "buffers": [{"byteLength": bin.len()}],
        "materials": used.iter().map(|m| json!({"name": m, "pbrMetallicRoughness": {"metallicFactor": 0}})).collect::<Vec<_>>(),
        "meshes": [{"name": name, "primitives": primitives}],
        "scene": 0,
        "scenes": [{"nodes": [0, nodes.len() - 1]}],
        "skins": [{"inverseBindMatrices": skin, "joints": joint}],
        "nodes": nodes,
    })
    .to_string();
    while text.len() % 4 != 0 {
        text.push(' ');
    }
    let mut out = Vec::with_capacity(28 + text.len() + bin.len());
    let word = |n: usize| (n as u32).to_le_bytes();
    out.extend_from_slice(b"glTF");
    out.extend(word(2));
    out.extend(word(28 + text.len() + bin.len()));
    out.extend(word(text.len()));
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(text.as_bytes());
    out.extend(word(bin.len()));
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn a_part_past_the_mesh_is_declined_before_room_is_made_for_it() {
        let skin = Skin { variable: false, most: 0, wide_bones: false, wide_weights: false, data: &[], at: &[] };
        let d = Data { wide: false, corners: &[0, 0, 1, 0, 9, 0], places: &[0; 36], tangent: 8, tangents: &[], maps: 1, full: false, uvs: &[], skin, colors: &[] };
        let of = |triangles, points| part(&d, &Section { material: 0, from: 0, triangles, first: 0, points, bones: vec![], shown: true }).err();
        for (triangles, points) in [(1, u32::MAX as usize), (u32::MAX as usize, 3), (1, 3)] {
            assert!(of(triangles, points).is_some(), "{triangles} {points}");
        }
        let many = |n: usize| (0..n).map(|_| Section { material: 0, from: 0, triangles: 1, first: 0, points: 3, bones: vec![], shown: true }).collect::<Vec<_>>();
        assert!(apart(&d, &many(4)).is_ok() && apart(&d, &many(9)).is_err());
    }

    struct Glb {
        json: Value,
        bin: Vec<u8>,
    }

    impl Glb {
        fn of(b: &[u8]) -> Glb {
            let n = u32_at(b, 3) as usize;
            Glb { json: serde_json::from_slice(&b[20..20 + n]).unwrap(), bin: b[28 + n..].to_vec() }
        }
        /// An accessor's numbers, whatever they are stored as.
        fn all(&self, i: &Value) -> (usize, Vec<f64>) {
            let a = &self.json["accessors"][i.as_u64().unwrap() as usize];
            let view = &self.json["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
            let int = |v: &Value| v.as_u64().unwrap_or(0) as usize;
            let n = match a["type"].as_str().unwrap() {
                "SCALAR" => 1,
                "VEC2" => 2,
                "VEC3" => 3,
                "VEC4" => 4,
                _ => 16,
            };
            let (kind, from) = (int(&a["componentType"]), int(&view["byteOffset"]) + int(&a["byteOffset"]));
            let each = [1, 1, 2, 2, 0, 4, 4][kind - 5120];
            let stride = Some(int(&view["byteStride"])).filter(|s| *s > 0).unwrap_or(n * each);
            let one = |b: &[u8]| match kind {
                5121 => f64::from(b[0]),
                5123 => f64::from(u16_at(b, 0)),
                5125 => f64::from(u32_at(b, 0)),
                _ => f64::from(f32_at(b, 0)),
            };
            (n, (0..int(&a["count"])).flat_map(|k| (0..n).map(move |c| from + k * stride + c * each)).map(|o| one(&self.bin[o..])).collect())
        }
    }

    /// How two glbs differ, and the most any number of each kind does.
    fn differ(ours: &Glb, kit: &Glb, most: &mut HashMap<String, f64>) -> Vec<String> {
        let mut said = Vec::new();
        let names = |g: &Glb, k: &str| g.json[k].as_array().unwrap().iter().map(|m| (m["name"].clone(), m["children"].clone())).collect::<Vec<_>>();
        for k in ["materials", "nodes"] {
            if names(ours, k) != names(kit, k) {
                said.push(format!("{k} {:.300} | {:.300}", format!("{:?}", names(ours, k)), format!("{:?}", names(kit, k))));
            }
        }
        if ours.json["skins"][0]["joints"] != kit.json["skins"][0]["joints"] {
            said.push("joints".into());
        }
        let mut near = |what: &str, a: &[f64], b: &[f64]| {
            if a.len() != b.len() {
                said.push(format!("{what} {} | {}", a.len(), b.len()));
                return;
            }
            let (i, off) = a.iter().zip(b).map(|(a, b)| (a - b).abs()).enumerate().fold((0, 0.0), |m, v| if v.1 > m.1 { v } else { m });
            let had = most.entry(what.to_string()).or_default();
            *had = had.max(off);
            if off > 0.0 {
                let n = a.iter().zip(b).filter(|(a, b)| a != b).count();
                said.push(format!("{what} at {i} of {} ({n} differ): {:?} | {:?}", a.len(), &a[i / 4 * 4..(i / 4 * 4 + 4).min(a.len())], &b[i / 4 * 4..(i / 4 * 4 + 4).min(a.len())]));
            }
        };
        for (a, b) in ours.json["nodes"].as_array().unwrap().iter().zip(kit.json["nodes"].as_array().unwrap()) {
            for (k, usual) in [("rotation", vec![0.0, 0.0, 0.0, 1.0]), ("translation", vec![0.0; 3]), ("scale", vec![1.0; 3])] {
                let of = |n: &Value| n[k].as_array().map_or(usual.clone(), |v| v.iter().map(|v| v.as_f64().unwrap()).collect());
                near(k, &of(a), &of(b));
            }
        }
        near("inverse", &ours.all(&ours.json["skins"][0]["inverseBindMatrices"]).1, &kit.all(&kit.json["skins"][0]["inverseBindMatrices"]).1);
        let parts = |g: &Glb| g.json["meshes"][0]["primitives"].as_array().unwrap().clone();
        let (a, b) = (parts(ours), parts(kit));
        near("parts", &vec![0.0; a.len()], &vec![0.0; b.len()]);
        for (a, b) in a.iter().zip(&b) {
            near("material", &[a["material"].as_f64().unwrap()], &[b["material"].as_f64().unwrap()]);
            // by corner, so the order of the points does not matter
            let by_corner = |g: &Glb, p: &Value, k: &str| {
                let ((n, all), at) = (g.all(&p["attributes"][k]), g.all(&p["indices"]).1);
                at.iter().flat_map(|i| all[*i as usize * n..(*i as usize + 1) * n].to_vec()).collect::<Vec<_>>()
            };
            for k in b["attributes"].as_object().unwrap().keys() {
                near(k, &by_corner(ours, a, k), &by_corner(kit, b, k));
            }
            near("points", &[ours.all(&a["attributes"]["POSITION"]).1.len() as f64], &[kit.all(&b["attributes"]["POSITION"]).1.len() as f64]);
        }
        said
    }

    #[test]
    #[ignore = "needs the game's files and the kit's answers"]
    fn meshes_the_same_as_the_kit() {
        let (mut most, mut wrong) = (HashMap::new(), 0);
        // a run also asks for some of the game's own, which it wrote over a mod's
        let var = |n: &str| std::path::PathBuf::from(std::env::var(n).unwrap());
        let bare = crate::xtra_preview_json::tests::assets(&var("RX_PAKS"), &var("RX_USMAP"), &[]);
        crate::xtra_preview_json::tests::each_kind("glb", &mut |of, path, kit| {
            let start = std::time::Instant::now();
            let ours = glb(of, path);
            let took = start.elapsed();
            let kit = Glb::of(&std::fs::read(kit).unwrap());
            let mut said = ours.map_or_else(|e| vec![format!("error {e}")], |b| differ(&Glb::of(&b), &kit, &mut most));
            if said.first().is_some_and(|e| e.starts_with("error")) {
                crate::xtra_preview_json::tests::kept(of, path);
            } else if !said.is_empty() {
                let own = glb(&bare, path).map_or_else(|e| vec![format!("error {e}")], |b| differ(&Glb::of(&b), &kit, &mut HashMap::new()));
                println!("{path} against the game's own: {own:#?}");
                if own.is_empty() {
                    said.clear();
                }
            }
            wrong += usize::from(!said.is_empty());
            println!("{path} {took:?} {}", if said.is_empty() { "the same".into() } else { format!("{:#?}", &said[..said.len().min(12)]) });
        });
        println!("the most each differs: {most:?}");
        assert_eq!(wrong, 0);
    }

    #[test]
    fn a_point_is_held_by_the_four_heaviest() {
        let held = heaviest(vec![(9, 0.1), (3, 0.2), (1, 0.2), (7, 0.4), (5, 0.3)]);
        assert_eq!(held.iter().map(|b| b.0).collect::<Vec<_>>(), [7, 5, 1, 3]);
        assert!((held.iter().map(|b| b.1).sum::<f32>() - 1.0).abs() < 1e-6);
        assert_eq!(json!(short(0.1)).to_string(), "0.1");
    }

    #[test]
    fn a_bone_undone_is_nothing() {
        let m = matrix([0.5, 0.5, 0.5, 0.5], [1.0, 2.0, 3.0], [2.0, 1.0, 0.5]);
        let same = times(&m, &undone(&m).unwrap());
        for (r, row) in same.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-12);
            }
        }
        assert!(undone(&matrix([0.0, 0.0, 0.0, 1.0], [0.0; 3], [0.0, 1.0, 1.0])).is_none());
    }
}
