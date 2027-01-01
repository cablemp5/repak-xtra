//! The scan pass's check of textures: only that one is fine, by all the preview kit's check goes by and more. Every other goes to the kit.

use std::collections::HashSet;
use std::sync::Arc;

use crate::xtra_asset_read::{properties, Pkg, Schema};
use crate::xtra_broken::is_package;
use crate::xtra_scan_pass::{Check, Fact, Loaded, Mod, Names};
use crate::xtra_usmap_diff::{flat, Structs};

const CLASS: &str = "Texture2D";

/// The formats whose mips' sizes are known here: name, bytes of a block, and its side in pixels. All are the kit's too.
const FORMATS: [(&str, u64, u64); 11] = [
    ("PF_BC7", 16, 4),
    ("PF_DXT5", 16, 4),
    ("PF_DXT1", 8, 4),
    ("PF_BC5", 16, 4),
    ("PF_BC4", 8, 4),
    ("PF_BC6H", 16, 4),
    ("PF_B8G8R8A8", 4, 1),
    ("PF_R8G8B8A8", 4, 1),
    ("PF_FloatRGBA", 8, 1),
    ("PF_G8", 1, 1),
    ("PF_G16", 2, 1),
];

/// Textures as the game stores them: whether a package holds one that reads whole, with a known format and every mip's bytes where they should be.
pub(crate) struct Textures {
    schema: Arc<Schema>,
    /// the class's properties of a kind every reader takes the same
    plain: HashSet<String>,
}

/// Kinds of a property the kit's reader and this one take alike: a fixed size or a counted list, nothing with a reader of its own.
fn plain(kind: &str) -> bool {
    matches!(kind, "Bool" | "Byte" | "Int" | "UInt32" | "Float" | "Double" | "Name" | "Object" | "Array<Object>" | "Struct<Guid>" | "Struct<IntPoint>") || kind.starts_with("Enum<")
}

impl Textures {
    pub(crate) fn new(schema: Arc<Schema>, structs: &Structs) -> Textures {
        let plain = flat(structs, CLASS).into_values().filter(|(_, kind)| plain(kind)).map(|(name, _)| name.to_lowercase()).collect();
        Textures { schema, plain }
    }

    /// `held`: how long the mod's own file of bulk data of a kind is for this package, None when it has none.
    fn fine(&self, b: &[u8], bulk: &[u8], names: &Names, held: &dyn Fn(u8) -> Option<u64>) -> Result<(), String> {
        let pkg = names.read(b)?;
        let [one] = &pkg.exports[..] else { return Err("more than one object, or none".into()) };
        if pkg.name_of(one.class, &self.schema).as_deref() != Some(CLASS) {
            return Err("another class".into());
        }
        // one not cooked, or a class's default object, has other data after its properties
        if pkg.flags & 0x8000_0000 == 0 || one.flags & 0x10 != 0 {
            return Err("its flags".into());
        }
        let after = if pkg.flags & 0x2000 == 0 {
            let mut b = Bytes(one.data);
            tags(&mut b, &pkg)?;
            b.is(&[0; 4], "an id of its own")?;
            b.0.len()
        } else {
            let (props, after) = properties(&pkg, 0, &self.schema).map_err(|_| "its properties")?;
            if let Some((name, _)) = props.iter().find(|(n, _)| !self.plain.contains(&n.to_lowercase())) {
                return Err(format!("the property {name}"));
            }
            after
        };
        native(&one.data[one.data.len() - after..], &pkg, &entries(bulk)?, held).map_err(Into::into)
    }
}

/// Where the bytes of a mip are: from, how many, and flags.
type Entry = (u64, u64, u32);

/// A package's bulk data map: its length, then its entries.
fn entries(b: &[u8]) -> Result<Vec<Entry>, &'static str> {
    let word = |b: &[u8]| b.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
    let (len, all) = b.split_at_checked(8).ok_or("no bulk data map")?;
    if word(len) != all.len() as u64 || all.len() % 32 != 0 {
        return Err("the bulk data map");
    }
    Ok(all.chunks_exact(32).map(|e| (word(&e[..8]), word(&e[16..24]), e[24..28].iter().rev().fold(0, |n, b| n << 8 | u32::from(*b)))).collect())
}

/// Properties that name themselves, up to the name None: each of a plain kind, and as long as that kind is.
fn tags(b: &mut Bytes, pkg: &Pkg) -> Result<(), &'static str> {
    loop {
        if b.name(pkg)? == "None" {
            return Ok(());
        }
        let kind = b.name(pkg)?;
        let len = b.u32()? as usize;
        b.is(&[0; 4], "a property's place")?;
        let of = match kind {
            "StructProperty" => {
                let of = b.name(pkg)?;
                b.take(16)?;
                of
            }
            "ByteProperty" | "EnumProperty" | "ArrayProperty" => b.name(pkg)?,
            "BoolProperty" => {
                if b.take(1)?[0] > 1 {
                    return Err("a flag that is neither on nor off");
                }
                ""
            }
            _ => "",
        };
        b.is(&[0], "a property's own id")?;
        let mut value = Bytes(b.take(len)?);
        match (kind, of) {
            ("BoolProperty", _) => {}
            ("IntProperty" | "FloatProperty" | "ObjectProperty", _) => {
                value.take(4)?;
            }
            ("ByteProperty", "None") => {
                value.take(1)?;
            }
            // stored as a byte or as a name, which of the two is not proven
            ("EnumProperty", "None") => return Err("an enum without a name"),
            ("NameProperty" | "EnumProperty" | "ByteProperty", _) => {
                value.any_name(pkg)?;
            }
            ("StructProperty", "Guid") => {
                value.take(16)?;
            }
            ("StructProperty", "IntPoint") => {
                value.take(8)?;
            }
            ("ArrayProperty", "ObjectProperty") => {
                let n = value.u32()? as usize;
                value.take(n.checked_mul(4).ok_or("cut short")?)?;
            }
            _ => return Err("a property's kind"),
        }
        if !value.0.is_empty() {
            return Err("a property's length");
        }
    }
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        let (b, rest) = self.0.split_at_checked(n).ok_or("cut short")?;
        self.0 = rest;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, &'static str> {
        self.take(4).map(|b| b.iter().rev().fold(0, |n, b| n << 8 | u32::from(*b)))
    }
    fn size(&mut self) -> Result<u64, &'static str> {
        self.u32().map(u64::from)
    }
    /// A name of the package's, with its number.
    fn any_name<'p>(&mut self, pkg: &'p Pkg) -> Result<(&'p str, u32), &'static str> {
        let (at, number) = (self.u32()? as usize, self.u32()?);
        Ok((pkg.names.get(at).filter(|_| number <= i32::MAX as u32).ok_or("a name out of range")?, number))
    }
    /// One without a number.
    fn name<'p>(&mut self, pkg: &'p Pkg) -> Result<&'p str, &'static str> {
        let (name, number) = self.any_name(pkg)?;
        if number == 0 { Ok(name) } else { Err("a numbered name") }
    }
    fn is(&mut self, bytes: &[u8], why: &'static str) -> Result<(), &'static str> {
        if self.take(bytes.len())? == bytes { Ok(()) } else { Err(why) }
    }
}

/// The payload is right here, in the package's file of bulk data, or in its optional one.
const INLINE: u32 = 0x40;
const SEPARATE: u32 = 0x100;
const OPTIONAL: u32 = 0x800;
/// Flags that say nothing more of where it is: at the end of its file, single use, never inline, once more in the optional file, and its place as it is.
const HARMLESS: u32 = 0x1 | 0x8 | 0x400 | 0x2000 | 0x1_0000;

/// What follows a texture's properties, read in the kit's order.
fn native(b: &[u8], pkg: &Pkg, bulk: &[Entry], held: &dyn Fn(u8) -> Option<u64>) -> Result<(), &'static str> {
    let mut b = Bytes(b);
    // twice what was stripped (the editor's data has to be), cooked, and its mips with it
    b.is(&[1, 0, 1, 0], "what was stripped")?;
    b.is(&[1, 0, 0, 0, 1, 0, 0, 0], "not cooked with its mips")?;
    let format = b.name(pkg)?;
    let before = b.0.len() as u64;
    let end = b.take(8)?.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
    b.is(&[0; 16], "derived data")?;
    let (w, h) = (b.size()?, b.size()?);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err("its size");
    }
    b.is(&[1, 0, 0, 0], "slices, or data of its own kind")?;
    let text = b.u32()? as usize;
    if text != format.len() + 1 || b.take(text)? != [format.as_bytes(), &[0]].concat() {
        return Err("its format is told twice, and not the same");
    }
    let (_, block, side) = FORMATS.into_iter().find(|f| f.0 == format).ok_or("its pixel format")?;
    b.is(&[0; 4], "its first mip")?;
    let mips = b.u32()?;
    if mips == 0 || mips > 15 {
        return Err("how many mips");
    }
    for i in 0..mips {
        let &(from, len, flags) = bulk.get(b.u32()? as usize).ok_or("a mip without an entry")?;
        let (mw, mh) = ((w >> i).max(1), (h >> i).max(1));
        if len != mw.div_ceil(side) * mh.div_ceil(side) * block {
            return Err("a mip's bytes");
        }
        let kind = match flags & !HARMLESS {
            INLINE => {
                b.take(usize::try_from(len).map_err(|_| "cut short")?)?;
                None
            }
            SEPARATE => Some(2),
            f if f == SEPARATE | OPTIONAL => Some(3),
            _ => return Err("where a mip is"),
        };
        if kind.is_some_and(|kind| held(kind).is_none_or(|all| from.checked_add(len).is_none_or(|to| to > all))) {
            return Err("a mip's bytes are not there");
        }
        if (b.size()?, b.size()?, b.u32()?) != (mw, mh, 1) {
            return Err("a mip's size");
        }
    }
    b.is(&[0; 4], "a virtual texture")?;
    // some packing tools count from past the count itself. The kit logs that and keeps what it read, and what it read is checked above
    let took = before - b.0.len() as u64;
    if took != end && end.checked_add(8) != Some(took) {
        return Err("it does not end where it says");
    }
    if b.name(pkg)? != "None" {
        return Err("a second format");
    }
    if b.0.is_empty() { Ok(()) } else { Err("more after its end") }
}

impl Check for Textures {
    fn name(&self) -> &'static str {
        "textures"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        // the kit goes through the container, so it sees a texture the list leaves out
        if !m.named() {
            return Err("packages its list does not name".into());
        }
        // the kit's own choice, by name
        Ok((0..m.len()).filter(|&f| is_package(m.raw(f)) && m.raw(f).rsplit(['/', '\\']).next().is_some_and(|n| n.as_bytes().get(..2).is_some_and(|p| p.eq_ignore_ascii_case(b"t_")))).collect())
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        let tell = |p: &Loaded| self.fine(p.bytes(), p.bulk()?, names, &|kind| m.bulk_len(&p.chunk, kind));
        seen.iter().map(|(_, p)| tell(p).map_or_else(Fact::Ask, |()| Fact::Current)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::{schema, Made};
    use std::collections::HashMap;

    /// A 16x8 PF_DXT1 texture of five mips: the first in the optional file, the second in the bulk file, the others right here.
    struct Texture {
        format: &'static str,
        /// told a second time, as text
        text: &'static str,
        cooked: [u8; 8],
        derived: u8,
        packed: u32,
        mips: Vec<(u32, u32, u64, u32)>,
        listed: Option<u32>,
        ends: u64,
        /// after the last name
        over: Vec<u8>,
        /// what a tag of some kinds has before its own id: an enum's name, or a flag
        of: &'static str,
        flag: Option<u8>,
        tag: (&'static str, u32, Vec<u8>),
        class: &'static str,
        more: bool,
        held: [Option<u64>; 2],
    }

    fn good() -> Texture {
        let mips = vec![(16, 8, 64, 0x1_0d01), (8, 4, 16, 0x1_0501), (4, 2, 8, 0x48), (2, 1, 8, 0x48), (1, 1, 8, 0x48)];
        Texture { format: "PF_DXT1", text: "PF_DXT1", cooked: [1, 0, 0, 0, 1, 0, 0, 0], derived: 0, packed: 1, mips, listed: None, ends: 0, over: Vec::new(), of: "", flag: None, tag: ("IntProperty", 4, vec![7, 0, 0, 0]), class: "Texture2D", more: false, held: [Some(16), Some(64)] }
    }

    /// `cut`: how many of the object's last bytes are missing.
    fn told_cut(t: &Texture, cut: usize) -> Result<(), String> {
        let mut m = Made::new("/Game/T_A");
        m.tagged = true;
        let mut b = Vec::new();
        for n in ["LODBias", t.tag.0] {
            b.extend(m.name(n).to_le_bytes());
        }
        b.extend(t.tag.1.to_le_bytes());
        b.extend([0; 4]);
        if !t.of.is_empty() {
            b.extend(m.name(t.of).to_le_bytes());
        }
        b.extend(t.flag);
        b.push(0);
        b.extend(&t.tag.2);
        b.extend(m.name("None").to_le_bytes());
        b.extend([0; 4]);
        b.extend([1, 0, 1, 0]);
        b.extend(t.cooked);
        b.extend(m.name(t.format).to_le_bytes());
        let mut p = vec![t.derived];
        p.extend([0; 15]);
        [16, 8, t.packed, t.text.len() as u32 + 1].iter().for_each(|v| p.extend(v.to_le_bytes()));
        p.extend(t.text.as_bytes());
        p.extend([0; 5]);
        p.extend(t.listed.unwrap_or(t.mips.len() as u32).to_le_bytes());
        let mut bulk = Vec::new();
        for (i, (w, h, len, flags)) in t.mips.iter().enumerate() {
            p.extend((i as u32).to_le_bytes());
            if flags & INLINE != 0 {
                p.extend(vec![9; *len as usize]);
            }
            [*w, *h, 1].iter().for_each(|v| p.extend(v.to_le_bytes()));
            [0, 0, *len].iter().for_each(|v| bulk.extend(v.to_le_bytes()));
            bulk.extend(u64::from(*flags).to_le_bytes());
        }
        p.extend([0; 4]);
        b.extend((p.len() as u64 + 8).wrapping_sub(t.ends).to_le_bytes());
        b.extend(p);
        b.extend(m.name("None").to_le_bytes());
        b.extend(&t.over);
        b.truncate(b.len().saturating_sub(cut));
        m.add("T_A", t.class, None, b);
        if t.more {
            m.add("T_B", "Texture2D", None, Vec::new());
        }
        let mut package = m.write();
        // cooked for the game, without the editor's data
        let flags = u32::from_le_bytes(package[16..20].try_into().unwrap()) | 0x8000_0000;
        package[16..20].copy_from_slice(&flags.to_le_bytes());
        assert_eq!(Pkg::read(&package).unwrap().flags, flags);
        let schema = Arc::new(schema());
        let moved = HashMap::new();
        let map = [&(bulk.len() as u64).to_le_bytes()[..], &bulk].concat();
        Textures { schema: schema.clone(), plain: HashSet::new() }.fine(&package, &map, &Names::new(&schema.scripts, &moved), &|kind| t.held[usize::from(kind) - 2])
    }

    fn told(change: impl FnOnce(&mut Texture)) -> Result<(), String> {
        let mut t = good();
        change(&mut t);
        told_cut(&t, 0)
    }

    #[test]
    fn a_texture_is_fine_only_with_all_of_it_where_and_as_it_should_be() {
        assert_eq!(told(|_| ()), Ok(()));
        assert_eq!(told(|t| t.ends = 8), Ok(()), "counted from past the count, as some tools do");
        let past = |back: u64| told(|t| t.ends = back);
        // as far back as the count itself reaches, one of these ends within 8 of the largest there is
        assert_eq!((9..400).find(|n| past(*n).is_ok()), None, "an end past any file");
        let bad: [(&str, Result<(), String>); 25] = [
            ("the bulk file is cut", told(|t| t.held[0] = Some(15))),
            ("there is no bulk file", told(|t| t.held[0] = None)),
            ("the optional file is cut", told(|t| t.held[1] = Some(63))),
            ("a mip of another width", told(|t| t.mips[1].0 = 16)),
            ("a mip of another height", told(|t| t.mips[4].1 = 4)),
            ("a mip kept at the size of a block", told(|t| (t.mips[3].0, t.mips[3].1) = (4, 4))),
            ("a mip's bytes too few for its size", told(|t| t.mips[1].2 = 8)),
            ("a mip's bytes too many", told(|t| t.mips[2].2 = 16)),
            ("a mip somewhere unknown", told(|t| t.mips[1].3 = 0x1000)),
            ("a mip said to be unused", told(|t| t.mips[1].3 = 0x120)),
            ("no mips", told(|t| t.mips.clear())),
            ("more mips than there are", told(|t| t.listed = Some(6))),
            ("fewer mips than there are", told(|t| t.listed = Some(4))),
            ("a format nobody knows", told(|t| (t.format, t.text) = ("PF_NotOne", "PF_NotOne"))),
            ("PF_Unknown", told(|t| (t.format, t.text) = ("PF_Unknown", "PF_Unknown"))),
            ("two formats", told(|t| t.text = "PF_BC7")),
            ("another format's sizes", told(|t| (t.format, t.text) = ("PF_BC7", "PF_BC7"))),
            ("not cooked", told(|t| t.cooked[0] = 0)),
            ("cooked without its mips", told(|t| t.cooked[4] = 0)),
            ("data derived elsewhere", told(|t| t.derived = 1)),
            ("data of its own kind", told(|t| t.packed = 1 | 1 << 30)),
            ("an end elsewhere", told(|t| t.ends = 4)),
            ("more after its end", told(|t| t.over = vec![0; 4])),
            ("another class", told(|t| t.class = "DataTable")),
            ("two textures", told(|t| t.more = true)),
        ];
        for (what, said) in bad {
            assert!(said.is_err(), "{what}");
        }
        assert!(told(|t| t.tag.1 = 8).is_err() && told(|t| t.tag = ("IntProperty", 8, vec![0; 8])).is_err(), "a property longer than its kind");
        let kind = |tag: &'static str, len: u32, of: &'static str, flag: Option<u8>| told(|t| (t.tag, t.of, t.flag) = ((tag, len, vec![0; len as usize]), of, flag));
        assert_eq!((kind("EnumProperty", 8, "EFilter", None), kind("ByteProperty", 1, "None", None)), (Ok(()), Ok(())));
        assert!(kind("EnumProperty", 8, "None", None).is_err() && kind("EnumProperty", 1, "None", None).is_err(), "an enum without a name");
        assert_eq!((kind("BoolProperty", 0, "", Some(0)), kind("BoolProperty", 0, "", Some(1))), (Ok(()), Ok(())));
        assert!(kind("BoolProperty", 0, "", Some(2)).is_err(), "a flag that is neither");
        assert!(told(|t| t.tag = ("MapProperty", 4, vec![0; 4])).is_err(), "a property not read here");
        assert!(told(|t| t.tag = ("NameProperty", 8, vec![200, 0, 0, 0, 0, 0, 0, 0])).is_err(), "a name the package does not have");
    }

    #[test]
    fn a_texture_cut_anywhere_is_never_fine() {
        assert_eq!(told_cut(&good(), 0), Ok(()));
        // past its length nothing of it is left
        assert_eq!((1..1000).find(|n| told_cut(&good(), *n).is_ok()), None);
    }
}
