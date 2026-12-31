//! A table's values from a mod onto the game's current table, as xtra_tables.rs merges their JSON, on the packages' own bytes.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::xtra_asset_read::{marked, Block, Declared, Holds, Item, Mark, Marks, Pkg, Target};
use crate::xtra_update_types::Layouts;
use crate::xtra_zen::{header, Names, Package};
use crate::xtra_zen_write::add_name;

type Res<T> = Result<T, String>;

/// The game's table with the mod's values in it.
#[derive(Debug, PartialEq)]
pub(crate) struct Merged {
    pub(crate) bytes: Vec<u8>,
    /// texts or row properties carried
    pub(crate) carried: usize,
    /// rows or keys only the mod has
    pub(crate) added: usize,
    /// object references left as the game's
    pub(crate) kept: usize,
    /// objects left out where the game's row has none
    pub(crate) left_out: usize,
}

struct Table<'a> {
    pkg: Pkg<'a>,
    export: usize,
    data: &'a [u8],
    /// None: its texts
    row: Option<String>,
    /// where the number of rows is, then each row
    count: Range<usize>,
    rows: Vec<Range<usize>>,
    marks: Marks,
    blocks: Vec<Block>,
}

fn table<'a>(bytes: &'a [u8], now: &Layouts) -> Res<Table<'a>> {
    let pkg = Pkg::read(bytes).ok_or("a package header of no known shape")?;
    if pkg.tagged() {
        return Err("a table whose values name themselves".into());
    }
    let mut more = Declared::default();
    more.add(&pkg, &now.schema);
    for export in 0..pkg.exports.len() {
        let (read, blocks, marks) = marked(&pkg, export, &now.schema, &more).map_err(|e| format!("a table that does not read: {e:?}"))?;
        let row = match &read.holds {
            Holds::Keys(_) => None,
            Holds::Rows(of, _) => Some(pkg.name_of(*of, &now.schema).ok_or("a row struct without a name")?.to_string()),
            _ => continue,
        };
        if read.after != 0 || read.disputed {
            return Err("a table with more than its rows".into());
        }
        let rows = marks.iter().filter(|m| m.0 == Mark::Row).map(|m| m.1.clone()).collect();
        let count = marks.iter().find(|m| m.0 == Mark::Count).ok_or("a table without a count")?.1.clone();
        return Ok(Table { data: pkg.exports[export].data, pkg, export, row, count, rows, marks, blocks });
    }
    Err("no table".into())
}

/// The game's names, with those the mod's values need after them.
struct NameList {
    all: Names,
    at: HashMap<String, u32>,
}

impl NameList {
    fn of(&mut self, text: &str) -> Res<u32> {
        if let Some(i) = self.at.get(text) {
            return Ok(*i);
        }
        let i = u32::try_from(add_name(&mut self.all, text)?).map_err(|_| "too many names")?;
        self.at.insert(text.into(), i);
        Ok(i)
    }
}

impl Table<'_> {
    fn within(&self, at: &Range<usize>) -> impl Iterator<Item = &(Mark, Range<usize>)> {
        let (from, to) = (self.marks.partition_point(|m| m.1.start < at.start), at.end);
        self.marks[from..].iter().take_while(move |m| m.1.start < to)
    }

    /// These bytes with each name where the other package has it.
    fn renamed(&self, at: &Range<usize>, names: &mut NameList) -> Res<Vec<u8>> {
        let mut b = self.data[at.clone()].to_vec();
        for (_, n) in self.within(at).filter(|m| m.0 == Mark::Name) {
            let o = n.start - at.start;
            let i = u32::from_le_bytes(b[o..o + 4].try_into().map_err(|_| "a name past its row")?);
            let text = self.pkg.names.get(i as usize).ok_or("a name the package does not have")?;
            b[o..o + 4].copy_from_slice(&names.of(text)?.to_le_bytes());
        }
        Ok(b)
    }

    /// Whether a value is or holds an object, whose number means another one in the other package.
    fn refers(&self, x: &Item, now: &Layouts, types: &mut Types) -> Res<bool> {
        if self.within(&x.at).any(|m| m.0 == Mark::Object) {
            return Ok(true);
        }
        let mut any = types.object(x, now)?;
        for b in self.blocks.iter().filter(|b| b.header.start >= x.at.start && b.header.end <= x.at.end) {
            for x in &b.items {
                any |= types.object(x, now)?;
            }
        }
        Ok(any)
    }

    fn row_block(&self, row: &Range<usize>) -> Res<&Block> {
        let at = row.start + 8;
        let b = self.blocks.binary_search_by_key(&at, |b| b.header.start).map(|i| &self.blocks[i]).map_err(|_| "a row without its values")?;
        let mut seen = HashSet::new();
        // UAssetTool finds a property by name alone, so the second of an array would go over the first
        if b.items.iter().any(|x| !seen.insert(x.name.as_ref())) {
            return Err("a row with an array of a fixed size".into());
        }
        Ok(b)
    }
}

#[derive(Default)]
struct Types(HashMap<String, HashMap<u32, (String, String)>>);

impl Types {
    /// Whether a property is an object itself, zero or not.
    fn object(&mut self, x: &Item, now: &Layouts) -> Res<bool> {
        let of = x.of.as_deref().ok_or("a value of a package's struct")?;
        let all = self.0.entry(of.to_string()).or_insert_with(|| now.flat(of));
        let (_, t) = u32::try_from(x.index).ok().and_then(|i| all.get(&i)).ok_or("a property without a type")?;
        if t.contains("Interface") {
            return Err("an interface in a row".into());
        }
        Ok(["Object", "WeakObject", "LazyObject"].contains(&t.split('<').next().unwrap_or_default()))
    }
}

fn text(b: &[u8]) -> Res<Option<String>> {
    let n = i32::from_le_bytes(b.get(..4).and_then(|b| b.try_into().ok()).ok_or("a text cut short")?);
    let b = &b[4..];
    match n {
        0 => Ok(None),
        1.. if b.is_ascii() => Ok(Some(String::from_utf8_lossy(&b[..b.len().saturating_sub(1)]).into_owned())),
        i32::MIN..0 => String::from_utf16(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take(b.len() / 2 - 1).collect::<Vec<_>>()).map(Some).map_err(|e| e.to_string()),
        _ => Err("a text in no known encoding".into()),
    }
}

fn texts(game: &Table, ours: &Table, names: &mut NameList, out: &mut Merged) -> Res<Vec<Vec<u8>>> {
    // where each row's key and text are, by key
    let read = |t: &Table| -> Res<Vec<(String, Option<String>, Range<usize>, Range<usize>)>> {
        let mut seen = HashSet::new();
        t.rows.iter().map(|row| {
            let mut strings = t.within(row).filter(|m| m.0 == Mark::Str).map(|m| m.1.clone());
            let (k, v) = strings.next().zip(strings.next()).ok_or("a key without its text")?;
            let key = text(&t.data[k.clone()])?.ok_or("a text without a key")?;
            if !seen.insert(key.clone()) {
                return Err("a key listed twice".into());
            }
            Ok((key, text(&t.data[v.clone()])?, k, v))
        }).collect()
    };
    let (theirs, mine) = (read(game)?, read(ours)?);
    // this game keeps tags with each text, and a table without a single row does not tell whether it does
    let tagged = |all: &[(_, _, _, Range<usize>)], t: &Table| all.first().zip(t.rows.first()).map(|(r, row)| row.end > r.3.end);
    let (tags, both) = tagged(&theirs, game).map(|t| (t, t && tagged(&mine, ours) == Some(true))).ok_or("an empty table")?;
    let at: HashMap<&str, usize> = theirs.iter().enumerate().map(|(i, r)| (r.0.as_str(), i)).collect();
    let mut rows: Vec<Vec<u8>> = game.rows.iter().map(|r| game.data[r.clone()].to_vec()).collect();
    for ((key, value, k, v), row) in mine.iter().zip(&ours.rows) {
        match at.get(key.as_str()) {
            Some(&i) if theirs[i].1 == *value => {}
            Some(&i) => {
                let (_, _, gk, gv) = &theirs[i];
                rows[i] = [&game.data[gk.clone()], &ours.data[v.clone()], &game.data[gv.end..game.rows[i].end]].concat();
                out.carried += 1;
            }
            None => {
                rows.push(if both { ours.renamed(row, names)? } else { [&ours.data[k.start..v.end], if tags { &[0; 4][..] } else { &[] }].concat() });
                out.added += 1;
            }
        }
    }
    Ok(rows)
}

fn rows(game: &Table, ours: &Table, now: &Layouts, names: &mut NameList, out: &mut Merged) -> Res<Vec<Vec<u8>>> {
    let named = |t: &Table| -> Res<Vec<String>> {
        let mut seen = HashSet::new();
        t.rows.iter().map(|r| {
            let word = |o: usize| u32::from_le_bytes(t.data[r.start + o..r.start + o + 4].try_into().unwrap_or_default());
            let n = format!("{}\0{}", t.pkg.names.get(word(0) as usize).ok_or("a row without a name")?, word(4));
            if seen.insert(n.clone()) { Ok(n) } else { Err("a row listed twice".into()) }
        }).collect()
    };
    let (theirs, mine) = (named(game)?, named(ours)?);
    let at: HashMap<&str, usize> = theirs.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut types = Types::default();
    let mut rows: Vec<Vec<u8>> = game.rows.iter().map(|r| game.data[r.clone()].to_vec()).collect();
    for (name, row) in mine.iter().zip(&ours.rows) {
        let b = ours.row_block(row)?;
        let Some(&i) = at.get(name.as_str()) else {
            let mut refers = false;
            for x in &b.items {
                refers |= ours.refers(x, now, &mut types)?;
            }
            if refers {
                out.kept += 1;
            } else {
                rows.push(ours.renamed(row, names)?);
                out.added += 1;
            }
            continue;
        };
        let g = game.row_block(&game.rows[i])?;
        if g.of != b.of {
            return Err("two tables of other rows".into());
        }
        let place = |x: &Item| u32::try_from(x.index).map_err(|_| "a property index");
        let mut values = g.items.iter().map(|x| Ok((place(x)?, x.zero, game.data[x.at.clone()].to_vec()))).collect::<Res<Vec<_>>>()?;
        let mut changed = false;
        for x in &b.items {
            let there = g.items.iter().find(|y| y.index == x.index);
            // an object's number is each package's own: the same one can name another object, and another one the same
            if let Some(y) = there.filter(|_| ours.within(&x.at).any(|m| m.0 == Mark::Object)) {
                if x.zero == y.zero && meaning(ours, &x.at)?.zip(meaning(game, &y.at)?).is_some_and(|(a, b)| a == b) {
                    continue;
                }
                out.kept += 1;
                continue;
            }
            // both rows are in today's layout, and the game's leaves out a property at its default
            let new = (place(x)?, x.zero, ours.renamed(&x.at, names)?);
            let slot = values.binary_search_by_key(&new.0, |v| v.0);
            if slot.is_ok_and(|i| values[i] == new) {
                continue;
            }
            if ours.refers(x, now, &mut types)? {
                match slot {
                    Ok(_) => out.kept += 1,
                    // no object is what a row without one means
                    Err(_) => out.left_out += usize::from(ours.data[x.at.clone()].iter().any(|b| *b != 0)),
                }
                continue;
            }
            match slot {
                Ok(i) => values[i] = new,
                Err(i) => values.insert(i, new),
            }
            out.carried += 1;
            changed = true;
        }
        if changed {
            let marks: Vec<(u32, bool)> = values.iter().map(|v| (v.0, v.1)).collect();
            let head = header(&marks, now.total(b.of.as_deref().ok_or("a row of a package's struct")?));
            rows[i] = [&game.data[game.rows[i].start..g.header.start], &head].concat();
            values.iter().for_each(|v| rows[i].extend(&v.2));
        }
    }
    Ok(rows)
}

/// A row's values, with each name and object as what it means in its own package. None: it holds one of the package's own objects that its path does not tell apart.
fn meaning(t: &Table, row: &Range<usize>) -> Res<Option<Vec<u8>>> {
    let (mut out, mut from) = (Vec::new(), row.start);
    for (mark, at) in t.within(row) {
        let word = || t.data.get(at.start..at.start + 4).and_then(|b| b.try_into().ok()).ok_or("a name past its row");
        let text = match mark {
            Mark::Name => t.pkg.names.get(u32::from_le_bytes(word()?) as usize).ok_or("a name the package does not have")?.to_string(),
            Mark::Object => match i32::from_le_bytes(word()?) {
                i @ i32::MIN..0 => match t.pkg.imports.get(!i as usize).ok_or("an object the package does not have")? {
                    Target::Package(p, hash) => format!("{} {hash:x}", t.pkg.imported.get(*p).ok_or("an object of no package")?.to_lowercase()),
                    Target::Export(i) => match own_path(t, *i)? { Some(path) => format!("own {path}"), None => return Ok(None) },
                    Target::Script(id) => format!("script {id:x}"),
                    Target::None | Target::Gone(_) => return Ok(None),
                },
                0 => "0".into(),
                i => match own_path(t, i as usize - 1)? { Some(path) => format!("own {path}"), None => return Ok(None) },
            },
            _ => continue,
        };
        out.extend(&t.data[from..at.start]);
        out.extend([&[0xff][..], text.as_bytes(), &[0xff]].concat());
        from = at.start + 4;
    }
    out.extend(&t.data[from..row.end]);
    Ok(Some(out))
}

/// The path of one of the package's own objects. None: another has the same one, or it does not end at the package.
fn own_path(t: &Table, i: usize) -> Res<Option<String>> {
    let mut at = t.pkg.exports.get(i).ok_or("an object the package does not have")?;
    // as deep as `path` goes
    for _ in 0..63 {
        let Target::Export(o) = at.outer else { break };
        at = t.pkg.exports.get(o).ok_or("an object the package does not have")?;
    }
    let path = t.pkg.path(i);
    let one = at.outer == Target::None && (0..t.pkg.exports.len()).filter(|&o| t.pkg.path(o) == path).count() == 1;
    Ok(one.then_some(path))
}

fn by_name(t: &Table) -> Res<HashMap<String, Option<Vec<u8>>>> {
    let all = t.rows.iter().map(|r| {
        let word = |o: usize| t.data.get(r.start + o..r.start + o + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).ok_or("a row without a name");
        let name = t.pkg.names.get(word(0)? as usize).ok_or("a row without a name")?;
        Ok((match word(4)? { 0 => name.to_string(), n => format!("{name}_{}", n - 1) }, meaning(t, &(r.start + 8..r.end))?))
    }).collect::<Res<HashMap<_, _>>>()?;
    if all.len() == t.rows.len() { Ok(all) } else { Err("a row listed twice".into()) }
}

/// The rows whose values differ between two tables, and those only one has.
pub(crate) fn changed_rows(ours: &[u8], game: &[u8], now: &Layouts) -> Res<Vec<String>> {
    let (ours, theirs) = (table(ours, now)?, table(game, now)?);
    if ours.row.is_none() || ours.row != theirs.row {
        return Err("two tables of other rows".into());
    }
    let (mine, theirs) = (by_name(&ours)?, by_name(&theirs)?);
    let mut out: Vec<String> = mine.iter().filter(|(k, v)| v.is_none() || theirs.get(*k) != Some(*v)).map(|(k, _)| k)
        .chain(theirs.keys().filter(|k| !mine.contains_key(*k))).cloned().collect();
    out.sort();
    Ok(out)
}

/// `ours`: the mod's table, in today's layout. An error leaves the file to UAssetTool.
pub(crate) fn merge(ours: &[u8], game: &[u8], now: &Layouts) -> Res<Merged> {
    let (ours, theirs) = (table(ours, now)?, table(game, now)?);
    if ours.row != theirs.row {
        return Err("two tables of other rows".into());
    }
    let mut p = Package::read(game)?;
    let all = std::mem::take(&mut p.names);
    let mut names = NameList { at: (0..).zip(&all.names).collect::<Vec<(u32, _)>>().into_iter().rev().map(|(i, n)| (n.text.clone(), i)).collect(), all };
    let mut out = Merged { bytes: Vec::new(), carried: 0, added: 0, kept: 0, left_out: 0 };
    let new = if theirs.row.is_none() { texts(&theirs, &ours, &mut names, &mut out)? } else { rows(&theirs, &ours, now, &mut names, &mut out)? };
    // UAssetTool lists every name of the mod's, used or not
    for n in ours.pkg.names.iter() {
        names.of(n)?;
    }
    p.names = names.all;
    let end = theirs.rows.last().map_or(theirs.count.end, |r| r.end);
    let mut data = theirs.data[..theirs.count.start].to_vec();
    data.extend(i32::try_from(new.len()).map_err(|_| "too many rows")?.to_le_bytes());
    new.iter().for_each(|r| data.extend(r));
    data.extend(&theirs.data[end..]);
    p.exports.get_mut(theirs.export).ok_or("exports read two ways")?.data = data;
    out.bytes = p.write()?;
    let back = table(&out.bytes, now)?;
    if back.rows.len() != new.len() {
        return Err("a merged table that reads back otherwise".into());
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn rows_of(bytes: &[u8], now: &Layouts) -> Res<HashMap<String, Vec<u8>>> {
    by_name(&table(bytes, now)?)?.into_iter().map(|(name, row)| Ok((name, row.ok_or("an object its path does not tell apart")?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::{native, Made};
    use crate::xtra_update_types::tests::built;

    fn now() -> Layouts {
        built(&[("StringTable", &[]), ("DataTable", &[("RowStruct", "Object")]), ("TestRow", &[("Value", "Int"), ("Tag", "Name"), ("Of", "Object")]), ("Actor", &[("First", "Int"), ("Tag", "Name"), ("Of", "Object"), ("Last", "Int")])], &[])
    }
    fn ints(b: &mut Vec<u8>, all: &[i32]) {
        all.iter().for_each(|v| b.extend(v.to_le_bytes()));
    }

    /// `tag`: how many names each text is saved with. None: a table from before they were.
    fn strings(rows: &[(&str, &str)], tag: Option<i32>) -> Vec<u8> {
        strings_after(&[], rows, tag)
    }
    /// `first`: names listed before the tag's.
    fn strings_after(first: &[&str], rows: &[(&str, &str)], tag: Option<i32>) -> Vec<u8> {
        let mut m = Made::new("/Game/ST");
        first.iter().for_each(|n| { m.name(n); });
        let word = m.name("Shown");
        let text = |b: &mut Vec<u8>, t: &str| {
            ints(b, &[t.len() as i32 + 1]);
            b.extend(t.as_bytes());
            b.push(0);
        };
        let mut b = vec![0, 1];
        ints(&mut b, &[0]);
        text(&mut b, "ST");
        ints(&mut b, &[rows.len() as i32]);
        for (k, v) in rows {
            text(&mut b, k);
            text(&mut b, v);
            if let Some(n) = tag {
                ints(&mut b, &[n]);
                (0..n).for_each(|_| b.extend(word.to_le_bytes()));
            }
        }
        if tag.is_some() {
            ints(&mut b, &[0]);
        }
        m.add("ST", "StringTable", None, b);
        m.write()
    }

    #[test]
    fn a_mods_texts_go_onto_the_games_keys_and_the_games_tags_stay() {
        let game = strings(&[("A", "old"), ("B", "new skin")], Some(0));
        let m = merge(&strings(&[("A", "mine"), ("C", "own")], None), &game, &now()).unwrap();
        assert_eq!((m.carried, m.added, m.kept), (1, 1, 0));
        assert_eq!(m.bytes, strings(&[("A", "mine"), ("B", "new skin"), ("C", "own")], Some(0)));
        let tagged = merge(&strings(&[("A", "mine")], None), &strings(&[("A", "old")], Some(1)), &now()).unwrap();
        assert_eq!(tagged.bytes, strings(&[("A", "mine")], Some(1)));
        assert_eq!(merge(&game, &game, &now()).unwrap(), Merged { bytes: game, carried: 0, added: 0, kept: 0, left_out: 0 });
    }

    #[test]
    fn a_name_the_game_cannot_hold_leaves_the_table_to_uassettool() {
        let game = strings(&[("A", "old")], Some(0));
        for name in ["\u{c9}cran".to_string(), "n".repeat(1024)] {
            assert!(merge(&strings_after(&[&name], &[("A", "mine")], Some(0)), &game, &now()).is_err(), "{name}");
        }
    }

    #[test]
    fn a_key_only_the_mod_has_keeps_its_tags() {
        let mine = strings(&[("A", "old"), ("C", "own")], Some(1));
        let m = merge(&mine, &strings_after(&["Other"], &[("A", "old")], Some(1)), &now()).unwrap();
        assert_eq!((m.carried, m.added), (0, 1));
        assert_eq!(m.bytes, strings_after(&["Other"], &[("A", "old"), ("C", "own")], Some(1)));
        let untagged = merge(&mine, &strings(&[("A", "old")], None), &now()).unwrap();
        assert_eq!(table(&untagged.bytes, &now()).unwrap().data, table(&strings(&[("A", "old"), ("C", "own")], None), &now()).unwrap().data, "a game table without tags gets none");
    }

    #[test]
    fn a_key_listed_twice_is_left_to_uassettool() {
        let (two, one) = (strings(&[("A", "x"), ("A", "y")], Some(0)), strings(&[("A", "z")], Some(0)));
        assert!(merge(&two, &one, &now()).is_err() && merge(&one, &two, &now()).is_err());
    }

    /// Each row's name, value, tag, and whether it names an object. `first`: names listed before them.
    fn rows(first: &[&str], all: &[(&str, i32, &str, bool)]) -> Vec<u8> {
        let mut m = Made::new("/Game/DT");
        first.iter().for_each(|n| { m.name(n); });
        let row = m.import(native("TestRow"));
        let mut b = vec![0, 3];
        ints(&mut b, &[row, 0, all.len() as i32]);
        for (name, value, tag, of) in all {
            b.extend(m.name(name).to_le_bytes());
            b.extend(if *of { [0, 7] } else { [0, 5] });
            ints(&mut b, &[*value]);
            b.extend(m.name(tag).to_le_bytes());
            if *of {
                ints(&mut b, &[row]);
            }
        }
        m.add("DT", "DataTable", None, b);
        m.write()
    }
    fn read(bytes: &[u8]) -> Vec<(String, i32, String, bool)> {
        let t = table(bytes, &now()).unwrap();
        let int = |o: usize| i32::from_le_bytes(t.data[o..o + 4].try_into().unwrap());
        let name = |o: usize| t.pkg.names[int(o) as usize].to_string();
        t.rows.iter().map(|r| (name(r.start), int(r.start + 10), name(r.start + 14), r.len() > 22)).collect()
    }

    #[test]
    fn a_mods_row_values_go_onto_the_games_rows_with_their_names_found_again() {
        let game = rows(&["First", "Second"], &[("A", 1, "Slow", false), ("B", 2, "Slow", false)]);
        let m = merge(&rows(&[], &[("B", 5, "Fast", false), ("C", 6, "Mine", false)]), &game, &now()).unwrap();
        assert_eq!((m.carried, m.added, m.kept), (2, 1, 0));
        let row = |n: &str, v, t: &str| (n.to_string(), v, t.to_string(), false);
        assert_eq!(read(&m.bytes), [row("A", 1, "Slow"), row("B", 5, "Fast"), row("C", 6, "Mine")]);
    }

    /// One row with these properties set, by index. "": saved as zero. The one name a value uses is in every table, so equal rows are equal bytes.
    fn wide(all: &[(u32, &str)]) -> Vec<u8> {
        let mut m = Made::new("/Game/DT");
        let row = m.import(native("Actor"));
        let mut b = vec![0, 3];
        ints(&mut b, &[row, 0, 1]);
        b.extend(m.name("A").to_le_bytes());
        m.name("Slow");
        b.extend(header(&all.iter().map(|x| (x.0, x.1.is_empty())).collect::<Vec<_>>(), 4));
        for (i, v) in all.iter().filter(|x| !x.1.is_empty()) {
            match i {
                1 => b.extend(m.name(v).to_le_bytes()),
                2 => ints(&mut b, &[row]),
                _ => ints(&mut b, &[v.parse().unwrap()]),
            }
        }
        m.add("DT", "DataTable", None, b);
        m.write()
    }

    #[test]
    fn a_value_the_games_row_leaves_at_its_default_is_carried_to_its_place() {
        let of = |mine: &[(u32, &str)], game: &[(u32, &str)]| {
            let m = merge(&wide(mine), &wide(game), &now()).unwrap();
            assert_eq!(m.kept, 0, "nothing Strict refuses");
            ((m.carried, m.added, m.left_out), m.bytes)
        };
        let all = [(0, "5"), (1, "Slow"), (3, "7")];
        assert_eq!(of(&all, &[(1, "Slow")]), ((2, 0, 0), wide(&all)), "first and last");
        assert_eq!(of(&[(1, "Slow")], &[(0, "5"), (3, "7")]), ((1, 0, 0), wide(&all)), "middle, and what the mod leaves out stays the game's");
        assert_eq!(of(&all, &[]), ((3, 0, 0), wide(&all)), "every one");
        let zero = [(0, ""), (1, "Slow"), (3, "")];
        assert_eq!(of(&zero, &[(1, "Slow")]), ((2, 0, 0), wide(&zero)), "a zero is a value too");
        for (object, told) in [("row", 1), ("", 0)] {
            assert_eq!(of(&[(1, "Slow"), (2, object)], &[(1, "Slow")]), ((0, 0, told), wide(&[(1, "Slow")])), "an object is left out, and none is no loss");
        }
    }

    #[test]
    fn a_changed_row_is_told_by_what_its_names_and_objects_mean() {
        let game = rows(&["First", "Second"], &[("A", 1, "Slow", true), ("B", 2, "Slow", false), ("Gone", 3, "Slow", false)]);
        // the same names at other places
        let told = |all: &[(&str, i32, &str, bool)]| changed_rows(&rows(&[], all), &game, &now()).unwrap();
        assert!(told(&[("Gone", 3, "Slow", false), ("A", 1, "Slow", true), ("B", 2, "Slow", false)]).is_empty());
        assert_eq!(told(&[("A", 1, "Slow", true), ("B", 2, "Fast", false), ("New", 1, "Slow", false)]), ["B", "Gone", "New"]);
        assert_eq!(told(&[("A", 1, "Slow", false), ("B", 9, "Slow", false), ("Gone", 3, "Slow", false)]), ["A", "B"]);
        assert!(changed_rows(&strings(&[("A", "x")], Some(0)), &game, &now()).is_err());
    }

    /// One row with a number, and an object the package imports after `first`.
    fn pointing(value: i32, to: &str, first: &[&str]) -> Vec<u8> {
        let mut m = Made::new("/Game/DT");
        let row = m.import(native("TestRow"));
        first.iter().for_each(|o| { m.import(native(o)); });
        let object = m.import(native(to));
        let mut b = vec![0, 3];
        ints(&mut b, &[row, 0, 1]);
        b.extend(m.name("A").to_le_bytes());
        b.extend([0, 7]);
        ints(&mut b, &[value]);
        b.extend(m.name("Slow").to_le_bytes());
        ints(&mut b, &[object]);
        m.add("DT", "DataTable", None, b);
        m.write()
    }

    #[test]
    fn an_object_inside_itself_is_never_told_apart() {
        let make = |parent: &str, cycle: bool| {
            let mut p = Package::read(&pointing(1, "Actor", &[])).unwrap();
            let mut outer = p.exports[0].clone();
            outer.name = add_name(&mut p.names, parent).unwrap() as u64;
            outer.outer = if cycle { 2 } else { u64::MAX };
            let mut child = outer.clone();
            child.name = add_name(&mut p.names, "Child").unwrap() as u64;
            child.outer = 1;
            p.exports.extend([outer, child]);
            p.bundles.extend([[1, 0], [1, 1], [2, 0], [2, 1]]);
            p.dep_headers.resize(3, [0; 5]);
            let data = &mut p.exports[0].data;
            let at = data.len() - 4;
            data[at..].copy_from_slice(&3i32.to_le_bytes());
            p.write().unwrap()
        };
        let game = make("First", false);
        let kept = |a: &[u8], b: &[u8]| merge(a, b, &now()).unwrap().kept;
        assert_eq!(kept(&game, &game), 0);
        assert_eq!(kept(&make("Second", false), &game), 1);
        let cycle = make("First", true);
        assert_eq!(kept(&cycle, &cycle), 1);
    }

    #[test]
    fn an_object_is_the_same_by_what_it_names_not_by_its_number() {
        let game = pointing(1, "Actor", &[]);
        let of = |mine: Vec<u8>| { let m = merge(&mine, &game, &now()).unwrap(); (m.carried, m.kept) };
        assert_eq!(of(pointing(5, "StringTable", &[])), (1, 1), "the same number for another object is a value the merge leaves out");
        assert_eq!(of(pointing(5, "Actor", &["StringTable"])), (1, 0), "another number for the same object loses nothing");
        assert_eq!(of(pointing(5, "Actor", &[])), (1, 0));
    }

    /// One row with a number, and the `to`th of the package's own objects, each a name and the one it is in.
    fn holding(value: i32, own: &[(&str, Option<usize>)], to: i32) -> Vec<u8> {
        let mut m = Made::new("/Game/DT");
        let row = m.import(native("TestRow"));
        let mut b = vec![0, 3];
        ints(&mut b, &[row, 0, 1]);
        b.extend(m.name("A").to_le_bytes());
        b.extend([0, 7]);
        ints(&mut b, &[value]);
        b.extend(m.name("Slow").to_le_bytes());
        ints(&mut b, &[to + 1]);
        m.add("DT", "DataTable", None, b);
        own.iter().for_each(|(name, outer)| { m.add(name, "Actor", outer.map(|o| o + 1), Vec::new()); });
        m.write()
    }

    #[test]
    fn an_object_of_the_same_package_is_told_by_its_whole_path() {
        const RED: [(&str, Option<usize>); 4] = [("Red", None), ("Blue", None), ("Icon", Some(0)), ("Icon", Some(1))];
        const BLUE: [(&str, Option<usize>); 4] = [("Blue", None), ("Red", None), ("Icon", Some(0)), ("Icon", Some(1))];
        let of = |mine: Vec<u8>, game: &[u8]| { let m = merge(&mine, game, &now()).unwrap(); (m.carried, m.kept, changed_rows(&mine, game, &now()).unwrap().len()) };
        let game = holding(1, &RED, 3);
        assert_eq!(of(holding(1, &RED, 4), &game), (0, 1, 1), "Blue/Icon is not Red/Icon");
        assert_eq!(of(holding(1, &BLUE, 3), &game), (0, 1, 1), "the same number too");
        assert_eq!(of(holding(1, &BLUE, 4), &game), (0, 0, 0), "Red/Icon listed in another place");
        let twice = holding(1, &[("Icon", None), ("Icon", None)], 1);
        assert_eq!(of(twice.clone(), &twice), (0, 1, 1), "which of the two is not certain");
    }

    #[test]
    fn an_object_in_a_row_stays_the_games() {
        // the mod's import is another number than the game's only when it differs, so a zero one stands for it
        let game = rows(&[], &[("A", 1, "Slow", true)]);
        let mut other = Package::read(&rows(&[], &[("A", 1, "Slow", true), ("New", 1, "Slow", true)])).unwrap();
        let at = other.exports[0].data.len() - 26 - 4;
        other.exports[0].data[at..at + 4].fill(0);
        let m = merge(&other.write().unwrap(), &game, &now()).unwrap();
        assert_eq!((m.carried, m.added, m.kept), (0, 0, 2), "one value, and one row that cannot be added");
        assert_eq!(read(&m.bytes), read(&game));
    }
}
