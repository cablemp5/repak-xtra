//! repakxtra: a PAK and an IoStore name one asset with different paths, so every path is compared lowercased in the Asset Explorer's normalized form
//! container file lists are cached by size and date, so a priority change reads no container again

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

pub struct Container {
    pub path: PathBuf,
    pub priority: Rank,
    pub files: Arc<Vec<String>>,
}

// Values above seven denote a legacy run of nines, whose length still determines the game's order.
// Keep every new rank below the sound merge pack and within signed 32-bit order too.
const NUMBERS: [&str; 7] = ["9999999", "10299999", "14999999", "15999999", "16999999", "17999999", "18999999"];
pub type Rank = (bool, usize);

pub fn digits(n: usize) -> String {
    match n {
        1..=7 => NUMBERS[n - 1].to_string(),
        _ => "9".repeat(n.min(255)),
    }
}

pub fn number(s: &str) -> Option<usize> {
    NUMBERS.iter().position(|&n| n == s).map(|i| i + 1)
        .or_else(|| (s.len() > 7 && s.bytes().all(|b| b == b'9')).then_some(s.len()))
}

/// Whether `n` (from `_<n>_P`) is a priority: one the app writes, or any run of nines.
pub fn is_rank_number(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b == b'9') || number(n).is_some()
}

pub fn displayed(n: usize) -> usize {
    if n > 7 { n - 6 } else { n }
}

pub fn patch_order(number: &str) -> u32 {
    // Windows Atoi saturates at LONG_MAX before the unsigned patch calculation.
    let version = if number.is_empty() { 0 } else { number.parse::<i32>().unwrap_or(i32::MAX).max(0) as u32 };
    (version + 1).wrapping_mul(100).wrapping_add(3)
}

pub fn mount(n: usize) -> u32 {
    patch_order(&digits(n))
}

pub fn rank(stem: &str) -> Rank {
    let n = stem.strip_suffix("_P").or_else(|| stem.strip_suffix("_p")).and_then(|s| s.rsplit_once('_')).and_then(|(_, s)| number(s));
    (stem.starts_with('!'), n.unwrap_or_default())
}

/// A mod's name and its priority number, without the leading ! and the _P. A number without _P is part of the name, except seven nines or more.
pub fn split_rank(stem: &str) -> (&str, Option<&str>) {
    let bare = stem.trim_start_matches('!');
    let patch = bare.strip_suffix("_P").or_else(|| bare.strip_suffix("_p"));
    let name = patch.unwrap_or(bare);
    let ranked = name.rsplit_once('_').filter(|(_, n)| {
        let nines = n.bytes().all(|b| b == b'9');
        if patch.is_some() { number(n).is_some() || nines && n.len() >= 2 } else { nines && n.len() >= 7 }
    });
    ranked.map_or((name, None), |(base, n)| (base, Some(n)))
}

/// As `split_rank`, and a single nine before _P counts too: snapshots match a renamed mod by it, an install must not.
pub fn unranked_name(stem: &str) -> &str {
    match split_rank(stem) {
        (name, None) if stem.ends_with("_P") || stem.ends_with("_p") => name.strip_suffix("_9").unwrap_or(name),
        (name, _) => name,
    }
}

/// The rank of a mod file, on or off: its name without the .pak, .bak_repak, .pak_disabled, .utoc, or .ucas.
pub fn rank_of(path: &Path) -> Rank {
    rank(crate::xtra_bundle::stem(path.file_name().and_then(|n| n.to_str()).unwrap_or("")))
}

/// The game compares the wrapped numbers within one Special state.
pub fn ordered(a: Rank, b: Rank) -> Option<std::cmp::Ordering> {
    (a.0 == b.0 && a.1 > 0 && b.1 > 0).then(|| mount(a.1).cmp(&mount(b.1)))
}

/// A rank in words for logs and the Why dialog: "!1", "1", "!", or "unranked".
pub fn rank_label((special, priority): Rank) -> String {
    match (special, priority) {
        (false, 0) => "unranked".into(),
        (true, 0) => "!".into(),
        (s, n) => format!("{}{}{}", if s { "!" } else { "" }, if n > 7 { "old " } else { "" }, displayed(n)),
    }
}

fn strip_rank_suffix(body: &str) -> Option<&str> {
    let (base, n) = body.strip_suffix("_P").or_else(|| body.strip_suffix("_p"))?.rsplit_once('_')?;
    is_rank_number(n).then_some(base)
}

/// Changing only Special keeps even an older priority suffix.
pub fn priority_stem(stem: &str, priority: usize, special: Option<bool>) -> String {
    let bare = stem.trim_start_matches('!');
    let bang = if special.unwrap_or(stem.starts_with('!')) { "!" } else { "" };
    if priority == rank(bare).1 || special.is_some() && priority == crate::asset_explorer::mod_priority(bare) {
        return format!("{bang}{bare}");
    }
    let mut base = bare;
    while let Some(b) = strip_rank_suffix(base) {
        base = b;
    }
    match priority {
        0 => format!("{bang}{base}"),
        n => {
            loop {
                if let Some(b) = strip_rank_suffix(base) { base = b; continue; }
                if let Some(b) = base.strip_suffix("_P") { base = b; continue; }
                break;
            }
            format!("{bang}{base}_{}_P", digits(n))
        }
    }
}

/// The comparison key for an asset path from either reader.
pub fn asset_key(raw: &str) -> String {
    crate::asset_explorer::normalize_asset_path(raw).to_lowercase()
}

pub(crate) fn is_metadata(path: &str) -> bool {
    path.ends_with("chunknames") || path.ends_with("patched_files") || path.contains("/patched_files")
}

/// A sound or config in an IoStore mod's own .pak. Cooked assets there are left out: whether the game reads them from it is not known.
fn is_loose(path: &str) -> bool {
    let p = path.to_lowercase();
    !is_metadata(&p) && !p.ends_with("chunknames") && ![".uasset", ".uexp", ".umap", ".ubulk", ".uptnl"].iter().any(|e| p.ends_with(e))
}

/// A container's files plus the loose ones in its .pak, from the .pak's own list. An empty container was not read, so it stays empty.
pub fn with_loose(mut container: Vec<String>, pak: &[String]) -> Vec<String> {
    if !container.is_empty() {
        container.extend(pak.iter().filter(|f| is_loose(f)).cloned());
    }
    container
}

/// every pair of containers at one priority that shares an asset, as (first, second, shared files in the first's spelling), in pairwise-loop order
pub fn find(mods: &[Container]) -> Vec<(usize, usize, Vec<String>)> {
    let mut by_priority: BTreeMap<(bool, u32), Vec<usize>> = BTreeMap::new();
    for (i, m) in mods.iter().enumerate() {
        by_priority.entry((m.priority.0, mount(m.priority.1))).or_default().push(i);
    }
    let mut pairs: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for members in by_priority.values().filter(|m| m.len() > 1) {
        // asset key -> (owner, that owner's spelling), one entry per owner
        let mut owners: HashMap<String, Vec<(usize, &str)>> = HashMap::new();
        for &i in members {
            for f in mods[i].files.iter().filter(|f| !is_metadata(f)) {
                let list = owners.entry(asset_key(f)).or_default();
                if list.last().map(|(o, _)| *o) != Some(i) {
                    list.push((i, f.as_str()));
                }
            }
        }
        for list in owners.values().filter(|l| l.len() > 1) {
            for (a, &(i, spelling)) in list.iter().enumerate() {
                for &(j, _) in &list[a + 1..] {
                    pairs.entry((i.min(j), i.max(j))).or_default().push(spelling.to_string());
                }
            }
        }
    }
    pairs
        .into_iter()
        .map(|((i, j), mut files)| {
            files.sort();
            (i, j, files)
        })
        .collect()
}

/// find, for who clashes with whom alone.
pub fn find_pairs(mods: &[Container]) -> Vec<(usize, usize)> {
    use rayon::prelude::*;
    let mut by_priority: BTreeMap<(bool, u32), Vec<usize>> = BTreeMap::new();
    for (i, m) in mods.iter().enumerate() {
        by_priority.entry((m.priority.0, mount(m.priority.1))).or_default().push(i);
    }
    let mut pairs = std::collections::BTreeSet::new();
    for members in by_priority.into_values().filter(|m| m.len() > 1) {
        let mut owners: Vec<(u128, usize)> = members.into_par_iter().flat_map_iter(|i| { let keys = keys_of(&mods[i].files); (0..keys.len()).map(move |n| (keys[n], i)) }).collect();
        owners.par_sort_unstable();
        owners.dedup();
        for same in owners.chunk_by(|a, b| a.0 == b.0) {
            for (n, a) in same.iter().enumerate() {
                pairs.extend(same[n + 1..].iter().map(|b| (a.1, b.1)));
            }
        }
    }
    pairs.into_iter().collect()
}

/// A file list's asset keys as numbers, made once for as long as files_cached holds the list.
fn keys_of(files: &Arc<Vec<String>>) -> Arc<Vec<u128>> {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    type Known = HashMap<usize, (std::sync::Weak<Vec<String>>, Arc<Vec<u128>>)>;
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    // the entry's Weak keeps the address from being given to another list
    let at = Arc::as_ptr(files) as usize;
    if let Some((_, keys)) = known.lock().unwrap().get(&at) {
        return keys.clone();
    }
    // two 64-bit halves: one alone could call two assets the same in a very large library
    let half = |n: u8, k: &str| BuildHasherDefault::<DefaultHasher>::default().hash_one((n, k)) as u128;
    let keys: Vec<u128> = files.iter().filter(|f| !is_metadata(f)).map(|f| asset_key(f)).map(|k| half(0, &k) << 64 | half(1, &k)).collect();
    let keys = Arc::new(keys);
    let mut known = known.lock().unwrap();
    known.retain(|_, (list, _)| list.strong_count() > 0);
    known.insert(at, (Arc::downgrade(files), keys.clone()));
    keys
}

type Fingerprint = (String, u64, Option<SystemTime>, u64, Option<SystemTime>);
type Lists = OnceLock<Mutex<HashMap<Fingerprint, Arc<Vec<String>>>>>;

fn fingerprint(pak: &Path, utoc: Option<&Path>) -> Option<Fingerprint> {
    let meta = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    let (len, mtime) = meta(pak)?;
    let (ulen, umtime) = utoc.and_then(meta).unwrap_or((0, None));
    // the name without its priority suffix, so a priority change (a rename) still finds the entry
    let name = pak.file_name()?.to_string_lossy().to_lowercase();
    let stem = crate::xtra_bundle::stem(&name);
    let base = unranked_name(stem).to_string();
    Some((base, len, mtime, ulen, umtime))
}

/// the container's file list, reread only when the PAK or its .utoc changed; failed reads are not kept, so a busy file is read again
pub fn files_cached(
    pak: &Path,
    utoc: Option<&Path>,
    read: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<Arc<Vec<String>>, String> {
    static CACHE: Lists = OnceLock::new();
    cached(&CACHE, pak, utoc, read)
}

pub fn combined_cached(
    pak: &Path,
    utoc: Option<&Path>,
    read: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<Arc<Vec<String>>, String> {
    static COMBINED: Lists = OnceLock::new();
    cached(&COMBINED, pak, utoc, read)
}

fn cached(
    lists: &Lists,
    pak: &Path,
    utoc: Option<&Path>,
    read: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<Arc<Vec<String>>, String> {
    let cache = lists.get_or_init(Default::default);
    let key = fingerprint(pak, utoc);
    if let Some(hit) = key.as_ref().and_then(|k| cache.lock().unwrap().get(k).cloned()) {
        return Ok(hit);
    }
    let files = Arc::new(read()?);
    // an empty list may be a container that could not be read just now (mod_files): asked again next time
    if let Some(k) = key.filter(|_| !files.is_empty()) {
        let mut c = cache.lock().unwrap();
        if c.len() > 5000 {
            c.clear(); // shortcut: whole-cache reset on overflow, fine for libraries under a few thousand mods
        }
        c.insert(k, files.clone());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, priority: usize, files: &[&str]) -> Container {
        Container { path: PathBuf::from(name), priority: (false, priority), files: Arc::new(files.iter().map(|s| s.to_string()).collect()) }
    }

    #[test]
    fn ranks_keep_special_apart_from_the_number() {
        assert_eq!(rank("Skin_9999999_P"), (false, 1));
        assert_eq!(rank("Skin_99999999_P"), (false, 8));
        assert_eq!(rank("!Skin_9999999_P"), (true, 1));
        assert_eq!(rank("Skin"), (false, 0), "unranked");
        assert_eq!(rank("Skin_1234567_P"), (false, 0), "digits the app does not write are no rank");
        assert_ne!(rank("!Skin_9999999_P"), rank("Other"), "! and unranked never tie");
        assert_ne!(rank("!Skin"), rank("Skin"), "! and no ! never tie");
        assert_eq!(rank_of(Path::new("m/Skin_9999999_P.pak.bak_repak")), (false, 1), "an off mod keeps its rank");
        assert_eq!(rank_of(Path::new("m/!Skin_99999999_P.bak_repak")), (true, 8));
        assert_eq!(ordered((false, 2), (false, 1)), Some(std::cmp::Ordering::Greater));
        assert_eq!(ordered((true, 1), (true, 1)), Some(std::cmp::Ordering::Equal));
        assert_eq!(ordered((true, 1), (false, 7)), None, "a ! mod against a numbered one: the app does not set it");
        assert_eq!(ordered((false, 0), (false, 1)), None, "unranked has no set order");
        assert_eq!([rank_label((false, 0)), rank_label((false, 3)), rank_label((true, 1)), rank_label((true, 0))], ["unranked", "3", "!1", "!"]);
    }

    #[test]
    fn windows_caps_the_patch_number_before_unsigned_arithmetic() {
        let scores: Vec<_> = (6..=13).map(|n| patch_order(&"9".repeat(n))).collect();
        assert_eq!(scores, [100_000_003, 1_000_000_003, 1_410_065_411, 1_215_752_195, 3, 3, 3, 3]);
        assert_eq!(["", "0", "1", "42", "2147483646", "2147483647", "2147483648"].map(patch_order),
            [103, 103, 203, 4303, u32::MAX - 96, 3, 3]);
        let mods = [c("A", 10, &["file"]), c("B", 13, &["file"])];
        assert_eq!(find_pairs(&mods), [(0, 1)]);
        assert_eq!(find(&mods).len(), 1);
    }

    #[test]
    fn priorities_follow_the_games_wrapping_mount_order() {
        let score = |stem: &str| patch_order(stem.split('_').nth(1).unwrap());
        let names: Vec<_> = (1..=7).map(|i| priority_stem("Skin", i, None)).collect();
        for pair in names.windows(2) { assert!(score(&pair[0]) < score(&pair[1]), "{pair:?}"); }
        assert!(mount(7) < patch_order("19999999") && mount(7) < i32::MAX as u32);
        assert_eq!(ordered(rank("A_99999999_P"), rank("B_999999999_P")), Some(std::cmp::Ordering::Greater));
    }

    #[test]
    fn priority_stem_steps_unranked_to_seven_and_back() {
        let mut stem = "My.Skin v2".to_string();
        for n in 1..=7 {
            stem = priority_stem(&stem, n, None);
            assert_eq!(stem, format!("My.Skin v2_{}_P", digits(n)));
            assert_eq!(rank(&stem), (false, n));
        }
        for n in (0..7).rev() {
            stem = priority_stem(&stem, n, None);
        }
        assert_eq!(stem, "My.Skin v2", "stepping below 1 is unranked, never !");
        assert_eq!(priority_stem("Skin_P", 1, None), "Skin_9999999_P", "a bare _P takes the suffix, as an install does");
        assert_eq!(priority_stem("Skin_P", 0, None), "Skin_P", "already unranked: no change");
    }

    #[test]
    fn every_priority_names_the_same_mod_and_loads_higher_under_a_capped_loader() {
        let loader = |n: &str| n.parse::<u64>().unwrap().min(99_999_999);
        for w in NUMBERS.windows(2) {
            assert!(loader(w[0]) < loader(w[1]), "{} under {} under a loader", w[0], w[1]);
        }
        for (i, n) in NUMBERS.iter().enumerate() {
            assert_eq!(rank(&format!("Skin_{n}_P")), (false, i + 1));
            assert_eq!(unranked_name(&format!("!skin_{n}_p")), "skin", "the same mod at every priority");
        }
        assert_eq!(unranked_name("voice_20261201_p"), "voice_20261201", "a date is part of the name");
        assert_eq!(unranked_name("voice_10299999"), "voice_10299999", "no _P: a name");
    }

    #[test]
    fn special_is_a_pure_prefix_toggle() {
        assert_eq!(priority_stem("Skin", 0, Some(true)), "!Skin", "Special on an unranked mod adds only the !");
        assert_eq!(priority_stem("!Skin", 0, Some(false)), "Skin");
        assert_eq!(priority_stem("!!New", 0, Some(false)), "New", "multiple leading ! all clear when Special is off");
        assert_eq!(priority_stem("Skin_9999999_P", 1, Some(true)), "!Skin_9999999_P");
        assert_eq!(priority_stem("!Skin_9999999_P", 1, Some(false)), "Skin_9999999_P");
        assert_eq!(priority_stem("Skin_9999999_P_9999999_P", 1, Some(true)), "!Skin_9999999_P_9999999_P", "the rest of the name stays");
        assert_eq!(priority_stem("!Skin_9999999_P", 3, None), "!Skin_14999999_P", "a number change keeps !");
        assert_eq!(priority_stem("!Skin_9999999_P", 0, None), "!Skin", "Unranked keeps ! too");
        assert_eq!(priority_stem("Skin_9999999_P", 0, None), "Skin", "stepping 1 down to Unranked never adds !");
    }

    #[test]
    fn only_priority_suffixes_come_off() {
        assert_eq!(priority_stem("Skin_9", 1, None), "Skin_9_9999999_P", "no _P: not a priority suffix");
        assert_eq!(priority_stem("Skin_9_9999999_P", 0, None), "Skin_9", "and back");
        assert_eq!(priority_stem("Skin_9999999_P_9999999_P", 0, None), "Skin", "stacked suffixes all come off");
        assert_eq!(rank(&priority_stem("Skin_9999999_P_9999999_P", 0, None)), (false, 0));
        assert_eq!(priority_stem("Skin_9999999_P_9999999_P", 2, None), "Skin_10299999_P");
        assert_eq!(priority_stem("Skin_9999999_P_P", 1, None), "Skin_9999999_P", "trailing _P over a rank suffix does not stack another suffix");
        assert_eq!(priority_stem("Skin_1234_P", 2, None), "Skin_1234_10299999_P", "digits that are not nines stay in the name");
    }

    #[test]
    fn a_sound_clashes_even_when_the_same_mod_also_changes_assets() {
        let mods = [c("hybrid", 1, &["A.uasset", "Voice.bnk", "chunknames"]), c("audio", 1, &["Voice.bnk", "chunknames"])];
        assert_eq!(find(&mods), [(0, 1, vec!["Voice.bnk".to_string()])]);
        assert_eq!(find_pairs(&mods), [(0, 1)]);
    }

    #[test]
    fn pak_and_iostore_spellings_of_one_asset_clash() {
        let mods = [
            c("A.pak", 1, &["Marvel/Content/Marvel/Characters/1026/X.uasset", "patched_files"]),
            c("B.pak", 1, &["/Game/Marvel/Characters/1026/X.uasset", "patched_files"]),
            c("C.pak", 1, &["../../../marvel/content/MARVEL/characters/1026/x.uasset"]),
            c("D.pak", 1, &["Marvel\\Content\\Marvel\\Characters\\1026\\Y.uasset"]),
            c("E.pak", 2, &["/Game/Marvel/Characters/1026/X.uasset"]),
        ];
        let found = find(&mods);
        let pairs: Vec<(usize, usize)> = found.iter().map(|(i, j, _)| (*i, *j)).collect();
        assert_eq!(pairs, [(0, 1), (0, 2), (1, 2)], "X is one asset in A, B and C; D differs; E is another priority");
        assert_eq!(found[0].2, ["Marvel/Content/Marvel/Characters/1026/X.uasset"], "first mod's spelling, patched_files excluded");
        assert_eq!(find_pairs(&mods), pairs);
        assert_eq!(find_pairs(&mods), pairs, "and from the kept keys");
    }

    #[test]
    fn a_hybrids_loose_sounds_and_configs_clash_too() {
        let list = |f: &[&str]| f.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let hybrid = |name: &str, asset: &str, pak: &[&str]| Container { path: PathBuf::from(name), priority: (false, 1), files: Arc::new(with_loose(list(&[asset]), &list(pak))) };
        let bank = "Marvel/Content/WwiseAudio/bnk_vo_1026.bnk";
        let mods = [hybrid("A.pak", "/Game/A.uasset", &["chunknames", "patched_files", bank]), hybrid("B.pak", "/Game/B.uasset", &["chunknames", "patched_files", bank]),
            c("Sound.pak", 1, &["../../../Marvel/Content/WwiseAudio/bnk_vo_1026.bnk"]), hybrid("C.pak", "/Game/C.uasset", &["chunknames", "patched_files"])];
        assert_eq!(find_pairs(&mods), [(0, 1), (0, 2), (1, 2)], "one sound bank in three mods, and never the .pak's own bookkeeping");
        assert_eq!(find(&mods)[0].2, [bank]);
        let plain = list(&["/Game/A.uasset"]);
        assert_eq!(with_loose(plain.clone(), &list(&["chunknames", "/Game/B.uasset"])), plain, "cooked assets are left out");
        assert!(with_loose(list(&[]), &list(&[bank])).is_empty(), "an unread container stays unread");
    }

    #[test]
    fn different_assets_do_not_clash() {
        let mods = [c("A.pak", 1, &["/Game/A.uasset"]), c("B.pak", 1, &["/Game/B.uasset"])];
        assert!(find(&mods).is_empty());
    }

    /// The old pairwise loop, kept here only to compare results and time on a synthetic library.
    fn old_pairwise(mods: &[Container]) -> Vec<(usize, usize, Vec<String>)> {
        use std::collections::HashSet;
        let mut out = Vec::new();
        for i in 0..mods.len() {
            for j in i + 1..mods.len() {
                if mods[i].priority != mods[j].priority {
                    continue;
                }
                let a: HashSet<String> = mods[i].files.iter().map(|f| asset_key(f)).collect();
                let b: HashSet<String> = mods[j].files.iter().map(|f| asset_key(f)).collect();
                if a.intersection(&b).next().is_some() {
                    let mut shared: Vec<String> =
                        mods[i].files.iter().filter(|f| b.contains(&asset_key(f))).cloned().collect();
                    shared.sort();
                    out.push((i, j, shared));
                }
            }
        }
        out
    }

    fn library(n: usize) -> Vec<Container> {
        // n mods at one priority, 60 files each, and each run of 25 mods shares one texture
        (0..n)
            .map(|i| {
                let mut files: Vec<String> = (0..60).map(|f| format!("/Game/Mods/M{i}/F{f}.uasset")).collect();
                files.push(format!("Marvel/Content/Shared/T{}.uasset", i / 25));
                Container { path: PathBuf::from(format!("M{i}.pak")), priority: (false, 1), files: Arc::new(files) }
            })
            .collect()
    }

    #[test]
    fn the_owner_map_matches_the_pairwise_result() {
        let mods = library(125);
        assert_eq!(find(&mods), old_pairwise(&mods));
        assert_eq!(find(&mods).len(), 5 * (25 * 24 / 2));
        let pairs = |mods: &[Container]| find(mods).into_iter().map(|(i, j, _)| (i, j)).collect::<Vec<_>>();
        assert_eq!(find_pairs(&mods), pairs(&mods));
        // a list that replaces another is read for itself, wherever it lies in memory
        for n in 1..40 {
            let mods = library(n);
            assert_eq!(find_pairs(&mods), pairs(&mods), "{n} mods");
        }
    }

    #[test]
    fn repeated_conflict_checks_reuse_combined_keys_until_either_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("Both.pak");
        let toc = pak.with_extension("utoc");
        std::fs::write(&pak, b"pak").unwrap();
        std::fs::write(&toc, b"toc").unwrap();
        let read = || combined_cached(&pak, Some(&toc), || Ok(vec!["A.uasset".into(), "B.bnk".into()])).unwrap();
        let first = read();
        assert!(Arc::ptr_eq(&keys_of(&first), &keys_of(&read())));
        assert_eq!(files_cached(&pak, Some(&toc), || Ok(vec!["A.uasset".into()])).unwrap().len(), 1);
        std::fs::write(&toc, b"new toc").unwrap();
        let second = read();
        assert!(!Arc::ptr_eq(&first, &second));
        std::fs::write(&pak, b"new pak").unwrap();
        assert!(!Arc::ptr_eq(&second, &read()));
    }

    #[test]
    fn a_priority_rename_reuses_the_cached_list() {
        let d = std::env::temp_dir().join(format!("repakxtra-conflicts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("Skin_9999999_P.pak");
        std::fs::write(&a, b"pak").unwrap();
        let reads = std::cell::Cell::new(0);
        let read = || { reads.set(reads.get() + 1); Ok(vec!["/Game/X.uasset".to_string()]) };
        files_cached(&a, None, read).unwrap();
        let b = d.join("Skin_99999999_P.pak");
        std::fs::rename(&a, &b).unwrap();
        files_cached(&b, None, read).unwrap();
        assert_eq!(reads.get(), 1, "renamed to another priority: no second read");
        std::fs::write(&b, b"changed pak").unwrap();
        files_cached(&b, None, read).unwrap();
        assert_eq!(reads.get(), 2, "new contents: read again");
        let empty = d.join("Busy_9999999_P.pak");
        std::fs::write(&empty, b"busy").unwrap();
        assert!(files_cached(&empty, None, || Ok(Vec::new())).unwrap().is_empty());
        assert_eq!(files_cached(&empty, None, read).unwrap().len(), 1, "an empty list is not kept: the file may have been busy");
        let _ = std::fs::remove_dir_all(&d);
    }
}
