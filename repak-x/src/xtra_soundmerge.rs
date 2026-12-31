//! repakxtra: merges sound mods that change the same Wwise bank into one pack at priority _19999999_P, since the game loads only one copy of each bank
//! The sound-only originals are switched off (kept, so a switch brings them back); the picks are saved in sound-merges.json

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::State;

use crate::install_mod::AES_KEY_HEX;

/// the game's pak priority from its name: 3, plus 100 x (n + 1) for a name ending _<n>_P (n of 1 or more), plus 100 for other _P names; higher wins, in 32 bits, so a longer run of nines wraps
fn pak_order(name: &str) -> u64 {
    let lower = name.to_lowercase();
    let stem = crate::xtra_bundle::stem(&lower);
    let Some(rest) = stem.strip_suffix("_p") else { return 3 };
    let n = rest.rsplit_once('_').map(|(_, n)| n).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    n.map_or(103, |n| u64::from(crate::xtra_conflicts::patch_order(n)))
}

/// Above every new priority, under the signed order limit, and reserved for merged sound packs.
const SUFFIX: &str = "_19999999_P";

/// Sections of a bank: (tag, body range). Err when a section runs past the end or bytes trail the last one.
pub(crate) fn sections(b: &[u8]) -> Result<Vec<([u8; 4], std::ops::Range<usize>)>, String> {
    let (mut out, mut o) = (Vec::new(), 0usize);
    while o + 8 <= b.len() {
        let tag: [u8; 4] = b[o..o + 4].try_into().unwrap();
        let size = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize;
        if size > b.len() - o - 8 {
            return Err(format!("section {} runs past the end", String::from_utf8_lossy(&tag)));
        }
        out.push((tag, o + 8..o + 8 + size));
        o += 8 + size;
    }
    if o != b.len() {
        return Err("bytes after the last section".into());
    }
    Ok(out)
}

/// A bank's media by id (its DIDX entries into DATA), in DIDX order.
pub(crate) fn media(b: &[u8]) -> Result<Vec<(u32, &[u8])>, String> {
    let secs = sections(b)?;
    let get = |t: &[u8; 4]| secs.iter().find(|(tag, _)| tag == t).map(|(_, r)| r.clone());
    let (Some(didx), Some(data)) = (get(b"DIDX"), get(b"DATA")) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for e in b[didx].chunks_exact(12) {
        let (id, off, size) = (u32::from_le_bytes(e[0..4].try_into().unwrap()), u32::from_le_bytes(e[4..8].try_into().unwrap()) as usize,
                               u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize);
        if off + size > data.len() {
            return Err(format!("media {id} points past DATA"));
        }
        out.push((id, &b[data.start + off..data.start + off + size]));
    }
    Ok(out)
}

fn section<'a>(b: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    sections(b).ok()?.into_iter().find(|(t, _)| t == tag).map(|(_, r)| &b[r])
}

/// The strictest power of two that reproduces every DIDX offset of the game's bank (bnk.py _infer_alignment).
pub(crate) fn alignment(entries: &[(u32, &[u8])], b: &[u8]) -> usize {
    let Some(didx) = section(b, b"DIDX") else { return 16 };
    let offs: Vec<(usize, usize)> = didx.chunks_exact(12).map(|e| (u32::from_le_bytes(e[4..8].try_into().unwrap()) as usize, u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize)).collect();
    if entries.len() < 2 {
        return 16;
    }
    [1usize, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096].into_iter()
        .filter(|a| { let mut cur: usize = 0; offs.iter().all(|&(o, s)| { let ok = cur.div_ceil(*a) * a == o; cur = o + s; ok }) })
        .max().unwrap_or(16)
}

/// a mod's changed media against the game's bank; an error when it lacks media the game has, meaning another game version
fn changes<'a>(game: &[(u32, &[u8])], bytes: &'a [u8]) -> Result<BTreeMap<u32, &'a [u8]>, String> {
    let theirs = media(bytes).map_err(|e| format!("it could not be read ({e})"))?;
    let ids: std::collections::HashSet<u32> = theirs.iter().map(|(id, _)| *id).collect();
    if game.iter().any(|(id, _)| !ids.contains(id)) {
        return Err("it was made for another game version (sounds the game's bank has are missing)".into());
    }
    let base: BTreeMap<u32, &[u8]> = game.iter().copied().collect();
    Ok(theirs.into_iter().filter(|(id, d)| base.get(id) != Some(d)).collect())
}

/// game bank with each mod's changed media, lowest priority first; picks decide a sound two or more mods change, and the most-picked mod supplies HIRC
fn build_bank(game: &[u8], mods: &[BTreeMap<u32, &[u8]>], hircs: &[Option<&[u8]>], picks: &BTreeMap<u32, usize>) -> Result<Vec<u8>, String> {
    build_bank_in(crate::xtra_container_write::MOST_HELD, game, mods, hircs, picks)
}

/// build_bank for a bank of at most `room` bytes.
fn build_bank_in(room: u64, game: &[u8], mods: &[BTreeMap<u32, &[u8]>], hircs: &[Option<&[u8]>], picks: &BTreeMap<u32, usize>) -> Result<Vec<u8>, String> {
    let base = media(game)?;
    let mut pick: BTreeMap<u32, &[u8]> = base.iter().copied().collect();
    for m in mods {
        pick.extend(m.iter().map(|(id, d)| (*id, *d)));
    }
    for (id, &i) in picks {
        if let Some(d) = mods.get(i).and_then(|m| m.get(id)) {
            pick.insert(*id, *d);
        }
    }
    let wins = |i: usize| picks.values().filter(|&&p| p == i).count();
    let hirc = (0..mods.len()).filter(|&i| hircs.get(i).copied().flatten().is_some()).max_by_key(|&i| (wins(i), i)).and_then(|i| hircs[i]);
    bank_with(room, game, &pick, hirc)
}

/// The game's bank with these sounds in it, of at most `room` bytes. `hirc` goes in place of the game's own.
pub(crate) fn bank_with(room: u64, game: &[u8], pick: &BTreeMap<u32, &[u8]>, hirc: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let align = alignment(&media(game)?, game);
    const BIG: &str = "it would be larger than a sound bank can be";
    let word = |n: usize| u32::try_from(n).map(u32::to_le_bytes).map_err(|_| BIG);
    let mut end = 0usize;
    for bytes in pick.values() {
        end = end.checked_next_multiple_of(align).and_then(|at| at.checked_add(bytes.len())).ok_or(BIG)?;
    }
    let index_len = pick.len().checked_mul(12).ok_or(BIG)?;
    let mut parts = sections(game)?;
    // An events-only bank gains its index and media together, immediately after the header.
    if !pick.is_empty() && !parts.iter().any(|(tag, _)| tag == b"DIDX") {
        let at = parts.iter().position(|(tag, _)| tag == b"BKHD").ok_or("missing bank header")? + 1;
        parts.splice(at..at, [(*b"DIDX", 0..0), (*b"DATA", 0..0)]);
    }
    let size = |(tag, r): &([u8; 4], std::ops::Range<usize>)| match tag {
        b"DIDX" => index_len,
        b"DATA" => end,
        b"HIRC" => hirc.map_or(r.len(), <[u8]>::len),
        _ => r.len(),
    };
    // A damaged index can name the same recording many times. Bound the expanded bank before allocating.
    let left = crate::xtra_container_write::held(room, parts.iter().map(|p| (size(p) as u64).checked_add(8)))?;
    let mut out = Vec::with_capacity(usize::try_from(room - left).map_err(|_| BIG)?);
    for part in parts {
        let length = word(size(&part))?;
        let (tag, r) = part;
        out.extend_from_slice(&tag);
        out.extend_from_slice(&length);
        match &tag {
            b"DIDX" => {
                let mut at = 0usize;
                for (id, bytes) in pick {
                    at = at.next_multiple_of(align);
                    out.extend_from_slice(&id.to_le_bytes());
                    out.extend_from_slice(&word(at)?);
                    out.extend_from_slice(&word(bytes.len())?);
                    at += bytes.len();
                }
            }
            b"DATA" => {
                let start = out.len();
                for bytes in pick.values() {
                    out.resize(start + (out.len() - start).next_multiple_of(align), 0);
                    out.extend_from_slice(bytes);
                }
            }
            b"HIRC" => out.extend_from_slice(hirc.unwrap_or(&game[r])),
            _ => out.extend_from_slice(&game[r]),
        }
    }
    Ok(out)
}

/// the pak's time and size in the key: a game update rewriting a pak in place is read again
fn cache_id(pak: &Path, inner: &str) -> (String, String) {
    let stamp = std::fs::metadata(pak).map(|m| format!("{:?}:{}", m.modified().ok(), m.len())).unwrap_or_default();
    (format!("{}|{stamp}", pak.to_string_lossy().to_lowercase()), inner.to_string())
}

/// extract for a file used once: what the window already read, else read and not kept.
fn read_once(pak: &Path, inner: &str) -> Option<Arc<Vec<u8>>> {
    let kept = cache().lock().unwrap().get(&cache_id(pak, inner)).cloned();
    kept.or_else(|| read_entry(pak, inner).map(Arc::new))
}

/// one file from a pak as bytes, or None when the pak has no such file; cached for the window's life
pub(crate) fn extract(pak: &Path, inner: &str) -> Option<Arc<Vec<u8>>> {
    let id = cache_id(pak, inner);
    if let Some(b) = cache().lock().unwrap().get(&id) {
        return Some(b.clone());
    }
    let bytes = read_entry(pak, inner).map(Arc::new);
    if let Some(b) = &bytes {
        let mut c = cache().lock().unwrap();
        let pak_key = id.0.split('|').next().unwrap_or("").to_string();
        c.retain(|(k, inner_k), _| !(k.split('|').next() == Some(pak_key.as_str()) && *inner_k == id.1)); // an older read of this file
        c.insert(id, b.clone());
    }
    bytes
}

/// extract without the cache.
fn read_entry(pak: &Path, inner: &str) -> Option<Vec<u8>> {
    if crate::xtra_native_route::enabled() {
        let read = crate::xtra_pak_index::file(pak, &crate::xtra_iostore_read::aes_key(), inner).ok_or_else(|| format!("{inner} could not be read"));
        match crate::xtra_native_route::or_tool(&pak_name(pak), read) {
            Ok(Some(b)) => return Some(b),
            Ok(None) => {}
            Err(e) => {
                log::warn!("{e}");
                return None;
            }
        }
    }
    let out = std::env::temp_dir().join(format!("repakxtra-sound-{}-{}.bin", std::process::id(), rand_id()));
    let req = serde_json::json!({ "action": "extract_pak_file", "file_path": pak.to_string_lossy(), "internal_path": inner,
                                  "output_path": out.to_string_lossy(), "aes_key": AES_KEY_HEX });
    let ok = uasset_toolkit::invoke_json(&req.to_string()).ok()
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok())
        .is_some_and(|v| v["success"].as_bool().or(v["Success"].as_bool()).unwrap_or(false));
    let bytes = if ok { std::fs::read(&out).ok() } else { None };
    let _ = std::fs::remove_file(&out);
    bytes
}

fn cache() -> &'static Mutex<HashMap<(String, String), Arc<Vec<u8>>>> {
    static C: std::sync::OnceLock<Mutex<HashMap<(String, String), Arc<Vec<u8>>>>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

fn rand_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// a sound's key is lowercase from wwiseaudio/ on, whatever the mod's spelling; a path that climbs (..) gets None
pub(crate) fn sound_key(path: &str) -> Option<String> {
    let l = path.replace('\\', "/").to_lowercase();
    let i = l.find("wwiseaudio/")?;
    let k = l[i..].to_string();
    ((k.ends_with(".bnk") || k.ends_with(".wem")) && !k.split('/').any(|s| s == "..")).then_some(k)
}

/// the game's sound files by key, patch paks first since bnk_ui_battle lives there, then pakchunkWwise; each index is read once
pub(crate) fn game_files(paks: &Path) -> Arc<SoundFiles> {
    GameList::of(paks).files
}

/// A loose sound of the game's, by its number (GameList::media).
pub(crate) fn game_media(paks: &Path, id: &str) -> Option<Arc<Vec<u8>>> {
    let game = GameList::of(paks);
    let (pak, inner) = game.media(id)?;
    read_once(pak, inner)
}

type SoundFiles = BTreeMap<String, (PathBuf, String)>;
type Again = std::collections::HashSet<String>;
/// The paks read, first wins, each with the list files_cached gave: another list of a pak is another one here.
type Lists = Vec<(PathBuf, Arc<Vec<String>>)>;
/// The last whole SoundFiles, until the game starts or ten minutes without use (xtra_idle).
static KEPT: Mutex<Option<(Lists, Arc<SoundFiles>, Arc<Again>)>> = Mutex::new(None);

pub(crate) fn release() -> bool {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let held = kept.as_ref().is_some_and(|(_, files, _)| Arc::strong_count(files) > 1);
    if !held { *kept = None }
    held
}

/// The game's sound files, and its first pak whose list could not be read: what is not in `files`, or is there from a pak `below` it, may be in that one.
#[derive(Default)]
struct GameList {
    files: Arc<SoundFiles>,
    /// those more than one pak has
    again: Arc<Again>,
    unread: Option<PathBuf>,
    below: Vec<PathBuf>,
}

impl GameList {
    fn of(paks: &Path) -> GameList {
        let mut list: Vec<PathBuf> = std::fs::read_dir(paks).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().starts_with("patch_") && n.to_lowercase().ends_with(".pak")))
            .collect();
        list.sort_by_key(|p| std::cmp::Reverse(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
        list.push(paks.join("pakchunkWwise-Windows.pak"));
        let (mut unread, mut below, mut read) = (None, Vec::new(), Lists::new());
        for pak in list {
            let Ok(files) = crate::xtra_conflicts::files_cached(&pak, None, || crate::xtra_details_direct::pak_names(&pak)) else {
                unread.get_or_insert(pak);
                continue;
            };
            if unread.is_some() {
                below.push(pak.clone());
            }
            read.push((pak, files));
        }
        if unread.is_some() {
            let (files, again) = GameList::index(&read);
            return GameList { files: Arc::new(files), again: Arc::new(again), unread, below };
        }
        let (files, again) = crate::xtra_idle::keep(|| {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let same = |was: &Lists| was.len() == read.len() && was.iter().zip(&read).all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1));
            if let Some((_, files, again)) = kept.as_ref().filter(|(was, ..)| same(was)) {
                return (files.clone(), again.clone());
            }
            let (files, again) = GameList::index(&read);
            let (files, again) = (Arc::new(files), Arc::new(again));
            *kept = Some((read, files.clone(), again.clone()));
            (files, again)
        });
        GameList { files, again, ..Default::default() }
    }

    fn index(lists: &Lists) -> (SoundFiles, Again) {
        let (mut out, mut again) = (SoundFiles::new(), Again::new());
        for (pak, files) in lists {
            for f in files.iter() {
                // the game pak's mount point is .../WwiseAudio/: its entries are /x.bnk or Media/xx/y.wem
                let k = sound_key(f).or_else(|| sound_key(&format!("wwiseaudio/{}", f.trim_start_matches('/'))));
                if let Some(k) = k {
                    if out.contains_key(&k) {
                        again.insert(k);
                    } else {
                        out.insert(k, (pak.clone(), f.clone()));
                    }
                }
            }
        }
        (out, again)
    }

    /// The one loose sound with this number. None: there is none, or which one the game plays is not certain.
    fn media(&self, id: &str) -> Option<&(PathBuf, String)> {
        let name = format!("/{id}.wem");
        let mut all = self.files.iter().filter(|(k, _)| k.starts_with("wwiseaudio/media/") && k.ends_with(&name));
        let (key, at) = all.next()?;
        (all.next().is_none() && self.unread.is_none() && !self.again.contains(key)).then_some(at)
    }

    /// The game's own bank. None: the game has none of that name.
    fn bank(&self, key: &str, read: Read) -> Result<Option<Arc<Vec<u8>>>, String> {
        let unread = |pak: &Path| format!("The game's {} could not be read from {}, so nothing was merged. Close the game, verify its files in its launcher, then try again.", bank_name(key), pak_name(pak));
        match (self.files.get(key).filter(|(pak, _)| !self.below.contains(pak)), &self.unread) {
            (Some((pak, inner)), _) => read(pak, inner).map(Some).ok_or_else(|| unread(pak)),
            (None, Some(pak)) => Err(unread(pak)),
            (None, None) => Ok(None),
        }
    }
}

/// Reads one file of a pak, None when it cannot.
type Read<'a> = &'a dyn Fn(&Path, &str) -> Option<Arc<Vec<u8>>>;

/// a selected mod's pak and its sound files by key, plus whether it holds anything besides sounds, which keeps it on after a merge
struct Source {
    path: PathBuf,
    sounds: BTreeMap<String, String>,
    only_sounds: bool,
}

impl Source {
    /// Its version of a sound it lists. One that cannot be read stops the merge: left out, the mod would be turned off and the sound gone.
    fn sound(&self, key: &str, read: Read) -> Result<Arc<Vec<u8>>, String> {
        self.sounds.get(key).and_then(|inner| read(&self.path, inner)).ok_or_else(|| self.unread(key))
    }

    fn unread(&self, key: &str) -> String {
        format!("{} in {} could not be read, so nothing was merged and no mod was turned off. Install that mod again, or merge without it.", key.rsplit('/').next().unwrap_or(key), file_label(&self.path.to_string_lossy()))
    }
}

/// Err when one of these banks is too damaged to take its sounds from.
fn all_whole(copies: &[(usize, Arc<Vec<u8>>)], src: &[Source], key: &str) -> Result<(), String> {
    copies.iter().find(|(_, b)| media(b).is_err()).map_or(Ok(()), |(i, _)| Err(src[*i].unread(key)))
}

/// Which mods have each sound file, by their place in `src`.
fn by_key(src: &[Source]) -> BTreeMap<&String, Vec<usize>> {
    let mut keys: BTreeMap<&String, Vec<usize>> = BTreeMap::new();
    for (i, s) in src.iter().enumerate() {
        for k in s.sounds.keys() {
            keys.entry(k).or_default().push(i);
        }
    }
    keys
}

fn index_of(src: &[Source], path: &str) -> Option<usize> {
    src.iter().position(|s| stem_of(&s.path) == stem_of(Path::new(path)))
}

/// legacy paks with sound files, lowest priority first; a tie goes by name, the later name winning, since the game's tie order is not known
fn sources(paths: &[String]) -> Vec<Source> {
    let mut out: Vec<Source> = paths.iter().map(PathBuf::from)
        .filter(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("pak") || x.eq_ignore_ascii_case("bak_repak")) && !crate::xtra_bundle::companion(p, "utoc").exists())
        .filter_map(|p| {
            let files = crate::xtra_conflicts::files_cached(&p, None, || crate::xtra_details_direct::pak_names(&p)).ok()?;
            let sounds: BTreeMap<String, String> = files.iter().filter_map(|f| Some((sound_key(f)?, f.clone()))).collect();
            let only_sounds = files.iter().all(|f| sound_key(f).is_some() || crate::asset_explorer::is_metadata_path(f));
            (!sounds.is_empty()).then_some(Source { path: p, sounds, only_sounds })
        }).collect();
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    out.sort_by(|a, b| pak_order(&name(&a.path)).cmp(&pak_order(&name(&b.path))).then(name(&a.path).cmp(&name(&b.path))));
    out
}

/// What the Merge sounds window shows for the selected mods.
#[derive(serde::Serialize, Default)]
pub struct Plan {
    /// the sound mods among the selection, lowest priority first (the indices below point here)
    pub mods: Vec<String>,
    /// files two or more of them change, with the sounds two or more change in each
    pub banks: Vec<PlanBank>,
    /// sounds only one of them changes: they come along as they are
    pub only_one: usize,
    /// mods left out of a file, and why
    pub skipped: Vec<(String, String)>,
    /// what else the merge does that is worth knowing
    pub notes: Vec<String>,
    /// files (banks, streamed sounds) two or more of them ship: none means they already play together
    pub shared_files: usize,
}

#[derive(serde::Serialize)]
pub struct PlanBank {
    /// the sound key (wwiseaudio/bnk_sfx_1026001.bnk, or a loose wwiseaudio/media/../x.wem)
    pub key: String,
    pub sounds: Vec<PlanSound>,
}

#[derive(serde::Serialize)]
pub struct PlanSound {
    /// the media id (a loose .wem: its file number)
    pub id: u32,
    /// the mods with their own version of it, and the one that wins today (the highest priority)
    pub has: Vec<usize>,
    pub pick: usize,
    /// a streamed sound's full file, beside the bank's short prefetch copy; picked with its row and played from this file
    pub stream: Option<String>,
}

pub(crate) fn paks_of(state: &State<'_, Arc<Mutex<crate::AppState>>>) -> Option<PathBuf> {
    let mods = state.lock().unwrap().game_path.clone();
    crate::xtra_broken::paks_dir(&mods)
}

/// A bank's file name for the window's notes: bnk_sfx_1026001.
fn bank_name(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).trim_end_matches(".bnk").to_string()
}

/// A mod's name for the window's notes: its file name without the priority suffix.
fn file_label(path: &str) -> String {
    let n = crate::xtra_bundle::stem_of(Path::new(path));
    match n.strip_suffix("_P").and_then(|r| r.rsplit_once('_')) {
        Some((head, num)) if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) => head.to_string(),
        _ => n,
    }
}

/// Packs sound files, by their path in the .pak, into `to`.
pub(crate) fn pack(to: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    pack_each(to, files.len(), |i| Ok((files[i].0.clone(), Cow::Borrowed(&files[i].1[..]))))
}

/// Each file written to `dir` for UAssetTool before the next is made: its path in the .pak, and where it is.
fn staged<'a>(dir: &Path, count: usize, file: impl Fn(usize) -> Result<(String, Cow<'a, [u8]>), String>) -> Result<Vec<(String, String)>, String> {
    (0..count).map(|i| {
        let (path, bytes) = file(i)?;
        let out = dir.join(i.to_string());
        std::fs::write(&out, bytes).map_err(|e| e.to_string())?;
        Ok((path, out.to_string_lossy().to_string()))
    }).collect()
}

/// pack for `count` files made one at a time, so only one is in memory. A file that cannot be made is the error, and no other packer is asked.
fn pack_each<'a>(to: &Path, count: usize, file: impl Fn(usize) -> Result<(String, Cow<'a, [u8]>), String>) -> Result<(), String> {
    if crate::xtra_native_route::enabled() {
        let mut stopped = None;
        let give = (0..count).map(|i| file(i).inspect_err(|e| stopped = Some(e.clone())));
        let made = crate::xtra_pak_write::save(to, "../../../", 0, give);
        if let Some(why) = stopped {
            return Err(why);
        }
        if crate::xtra_native_route::or_tool(&pak_name(to), made)?.is_some() {
            return Ok(());
        }
    }
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let entries = staged(tmp.path(), count, file)?;
    uasset_toolkit::create_pak(&to.to_string_lossy(), entries, Some("../../../"), Some(0), Some(AES_KEY_HEX)).map(|_| ()).map_err(|e| e.to_string())
}

fn pak_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A sound of its own, not a bank (sound_key() gives lowercase).
fn is_loose(key: &str) -> bool {
    key.ends_with(".wem")
}

/// A loose .wem's number (its file name), the id the window keys it by.
fn wem_id(key: &str) -> u32 {
    key.rsplit('/').next().and_then(|n| n.strip_suffix(".wem")).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// lists every sound two or more selected mods change; each shared bank is read once and kept for playing and building
#[tauri::command]
pub async fn sound_merge_plan(paths: Vec<String>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Plan, String> {
    let paks = paks_of(&state).ok_or("The game folder is not set.")?;
    tauri::async_runtime::spawn_blocking(move || {
        cache().lock().unwrap().clear();
        let src = sources(&paths);
        let game = if src.iter().any(|s| s.sounds.keys().any(|k| k.ends_with(".bnk"))) { GameList::of(&paks) } else { GameList::default() };
        plan_of(&paths, &src, &game, &extract, &read_once)
    }).await.map_err(|e| e.to_string())?
}

/// `once`: reads a file only counted here, without keeping it.
fn plan_of(paths: &[String], src: &[Source], game: &GameList, read: Read, once: Read) -> Result<Plan, String> {
    let mut plan = Plan { mods: src.iter().map(|s| s.path.to_string_lossy().to_string()).collect(), ..Default::default() };
    for p in paths.iter().filter(|p| !src.iter().any(|s| stem_of(&s.path) == stem_of(Path::new(p)))) {
        plan.skipped.push((p.clone(), "only sound mods packed as a single .pak can be merged".into()));
    }
    for (key, who) in by_key(src) {
        if who.len() < 2 {
            // one mod's bank: every sound it changes comes along (counted against the game's when it has one)
            let s = &src[who[0]];
            plan.only_one += if key.ends_with(".bnk") {
                // it goes in whole, so the game's is only needed for this count
                let g = game.files.get(key).and_then(|(p, e)| once(p, e));
                let m = s.sound(key, once)?;
                match g {
                    Some(g) => media(&g).ok().and_then(|gm| changes(&gm, &m).ok()).map_or(0, |c| c.len()),
                    None => media(&m).map_or(0, |x| x.len()),
                }
            } else { 1 };
            continue;
        }
        let copies = who.iter().map(|&i| Ok((i, src[i].sound(key, read)?))).collect::<Result<Vec<_>, String>>()?;
        if is_loose(key) {
            let has: Vec<usize> = copies.iter().map(|(i, _)| *i).collect();
            plan.shared_files += 1;
            if has.len() > 1 && copies.iter().any(|(_, d)| *d != copies[0].1) {
                plan.banks.push(PlanBank { key: key.clone(), sounds: vec![PlanSound { id: wem_id(key), pick: *has.last().unwrap(), has, stream: None }] });
            }
            continue;
        }
        plan.shared_files += 1;
        let Some(g) = game.bank(key, read)? else {
            // a bank the game lacks: the highest-priority mod's plays whole, as it does today
            plan.notes.push(format!("{} is not in the game, so {}'s version of it is used whole.", bank_name(key), file_label(&plan.mods[*who.last().unwrap()])));
            continue;
        };
        let gm = media(&g)?;
        all_whole(&copies, src, key)?;
        let mut by_id: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, m) in &copies {
            match changes(&gm, m) {
                Ok(c) => c.keys().for_each(|id| by_id.entry(*id).or_default().push(*i)),
                Err(why) => plan.skipped.push((plan.mods[*i].clone(), format!("left out of {}: {why}", bank_name(key)))),
            }
        }
        // 7: only one HIRC (which media each sound plays) survives a bank
        let distinct = {
            let mut v: Vec<Vec<u8>> = copies.iter()
                .filter_map(|(_, m)| section(m, b"HIRC").filter(|h| Some(*h) != section(&g, b"HIRC")).map(|h| h.to_vec())).collect();
            v.sort();
            v.dedup();
            v.len()
        };
        if distinct > 1 {
            plan.notes.push(format!("Two or more of these mods also change how {} plays its sounds: the mod you pick most keeps its version of that.", bank_name(key)));
        }
        let mut sounds = Vec::new();
        for (id, has) in by_id {
            if has.len() > 1 {
                sounds.push(PlanSound { id, pick: *has.last().unwrap(), has, stream: None });
            } else {
                plan.only_one += 1;
            }
        }
        if !sounds.is_empty() {
            plan.banks.push(PlanBank { key: key.clone(), sounds });
        }
    }
    // a streamed sound shows once when the same mods change both its parts: else one pick could not decide both
    let mut apart: BTreeMap<(bool, Vec<usize>, Vec<usize>), usize> = BTreeMap::new();
    for (wem, who) in by_key(src).into_iter().filter(|(k, _)| is_loose(k)) {
        let id = wem_id(wem);
        let rows: Vec<(usize, usize)> = plan.banks.iter().enumerate().filter(|(_, b)| !is_loose(&b.key))
            .flat_map(|(b, bank)| bank.sounds.iter().enumerate().filter(|(_, s)| s.id == id).map(move |(s, _)| (b, s))).collect();
        let own = plan.banks.iter().position(|b| b.key == *wem);
        if let (Some(own), [(b, s)]) = (own, &rows[..]) {
            let row = &mut plan.banks[*b].sounds[*s];
            if row.stream.is_none() && row.has == who {
                row.stream = Some(wem.clone());
                plan.banks.remove(own);
                continue;
            }
        }
        let start: std::collections::BTreeSet<usize> = rows.iter().flat_map(|(b, s)| plan.banks[*b].sounds[*s].has.iter().copied()).collect();
        // without a row every mod that has the recording has the same one
        if !rows.is_empty() && (own.is_some() || !start.iter().all(|i| who.contains(i))) {
            *apart.entry((own.is_some(), start.into_iter().collect(), who)).or_default() += 1;
        }
    }
    for ((picked, start, full), n) in apart {
        let names = |of: &[usize]| and(&of.iter().map(|i| file_label(&plan.mods[*i])).collect::<Vec<_>>());
        let (what, their) = if n == 1 { ("1 sound comes".to_string(), "its") } else { (format!("{n} sounds come"), "their") };
        let parts = format!("{what} in two parts, a short start in the sound bank and {their} full recording in a separate file. {} change the start, and {} {} the full recording", names(&start), names(&full), if full.len() == 1 { "changes" } else { "change" });
        plan.notes.push(if picked { format!("{parts}, so each part has its own pick here. Pick the same mod for both where you can.") }
            else { format!("{parts}, which plays whichever mod you pick for the start.") });
    }
    Ok(plan)
}

/// "A", "A and B", "A, B, and C".
fn and(names: &[String]) -> String {
    match names {
        [all @ .., last] if all.len() > 1 => format!("{}, and {last}", all.join(", ")),
        _ => names.join(" and "),
    }
}

/// What the window picked: sound key -> media id -> mod path.
type Picks = BTreeMap<String, BTreeMap<String, String>>;

/// One file of the merged pack: its path in the .pak and its bytes.
fn merged_file(key: &str, who: &[usize], src: &[Source], picks: &Picks, game: &GameList, read: Read) -> Result<(String, Vec<u8>), String> {
    // the entry's case from the first mod's own spelling
    let own = &src[who[0]].sounds[key];
    let file = format!("Marvel/Content/{}", &own[own.to_lowercase().find("wwiseaudio/").unwrap_or(0)..]);
    let top = *who.last().unwrap();
    let whole = |i: usize| src[i].sound(key, read).map(Arc::unwrap_or_clone);
    if who.len() == 1 {
        return Ok((file, whole(top)?));
    }
    if is_loose(key) {
        let chosen = picks.get(key).and_then(|m| m.get(&wem_id(key).to_string())).and_then(|p| index_of(src, p));
        return Ok((file, whole(chosen.filter(|i| who.contains(i)).unwrap_or(top))?));
    }
    let copies = who.iter().map(|&i| Ok((i, src[i].sound(key, read)?))).collect::<Result<Vec<_>, String>>()?;
    let Some(g) = game.bank(key, read)? else { return Ok((file, whole(top)?)) };
    let gm = media(&g)?;
    all_whole(&copies, src, key)?;
    let mut mods = Vec::new();
    let mut hircs = Vec::new();
    let mut at = Vec::new(); // position in mods -> source index
    for (i, b) in &copies {
        if let Ok(c) = changes(&gm, b) {
            mods.push(c);
            hircs.push(section(b, b"HIRC").filter(|h| Some(*h) != section(&g, b"HIRC")));
            at.push(*i);
        }
    }
    if mods.is_empty() {
        return Ok((file, whole(top)?));
    }
    let mut p = BTreeMap::new();
    for (id_s, path) in picks.get(key).into_iter().flatten() {
        if let (Ok(id), Some(i)) = (id_s.parse::<u32>(), index_of(src, path)) {
            if let Some(pos) = at.iter().position(|&x| x == i) {
                p.insert(id, pos);
            }
        }
    }
    let bytes = build_bank(&g, &mods, &hircs, &p).map_err(|e| format!("{file} could not be merged ({e})"))?;
    Ok((file, bytes))
}

/// One mod's version of a sound, decoded to WAV by the preview kit's vgmstream, as bytes for the window to play.
#[tauri::command]
pub async fn sound_merge_play(path: String, key: String, id: u32) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = crate::xtra_sounds::vgmstream();
        if !exe.is_file() {
            return Err("The sound decoder is missing. Reinstall the app.".to_string());
        }
        let src = sources(&[path]);
        let s = src.first().ok_or("This mod has no sound files.")?;
        let file = extract(&s.path, s.sounds.get(&key).ok_or("This mod does not change that file.")?).ok_or("The sound could not be read.")?;
        let wem = if is_loose(&key) { file.to_vec() } else {
            media(&file)?.into_iter().find(|(m, _)| *m == id).map(|(_, d)| d.to_vec()).ok_or("This mod has no version of that sound.")?
        };
        decode_wem(&exe, wem).map(tauri::ipc::Response::new)
    }).await.map_err(|e| e.to_string())?
}

/// A .wem as WAV bytes, through the preview kit's vgmstream (`exe`). Also the Sounds tab's Play original.
pub(crate) fn decode_wem(exe: &Path, wem: Vec<u8>) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (inp, out) = (dir.path().join("in.wem"), dir.path().join("out.wav"));
    std::fs::write(&inp, wem).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("-o").arg(&out).arg(&inp).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    std::fs::read(&out).ok().filter(|_| ok).ok_or_else(|| "The sound could not be decoded.".to_string())
}

/// what a merged pack was made from, keyed by its lowercase file stem, so a source switched off still matches
fn store_path() -> PathBuf {
    crate::app_dir().join("sound-merges.json")
}

type Store = serde_json::Map<String, serde_json::Value>;

/// The saved picks and the file's bytes. Only a missing file is no picks and None. InvalidData: the file is damaged.
fn read_store(saved: &Path) -> std::io::Result<(Store, Option<Vec<u8>>)> {
    match std::fs::read(saved) {
        Ok(b) => serde_json::from_slice(&b).map(|store| (store, Some(b))).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Store::new(), None)),
        Err(e) => Err(e),
    }
}

struct Opened {
    store: Store,
    before: Option<Vec<u8>>,
    damaged: Option<String>,
}

/// The saved picks to add to, and the bytes that put them back: None when the file is not there. A damaged list is kept under another name, and the note says so.
fn open_store(saved: &Path) -> Result<Opened, String> {
    let e = match read_store(saved) {
        Ok((store, before)) => return Ok(Opened { store, before, damaged: None }),
        Err(e) => e,
    };
    if e.kind() != std::io::ErrorKind::InvalidData {
        return Err(format!("The saved picks of your merged packs could not be read, so nothing was changed. Another program may have the file open. Try again ({e})"));
    }
    let name = pak_name(saved);
    let aside = |n: u32| if n == 1 { format!("{name}.damaged") } else { format!("{name}.damaged-{n}") };
    let free = (1..).map(aside).find(|n| !saved.with_file_name(n).exists()).unwrap();
    crate::xtra_bundle::move_new(saved, &saved.with_file_name(&free))
        .map_err(|e| format!("The saved picks of your merged packs are damaged and could not be set aside, so nothing was changed ({e})"))?;
    let damaged = Some(format!("The saved picks of your earlier merged packs were damaged, so that list was kept as {free} and a new one was started."));
    Ok(Opened { store: Store::new(), before: None, damaged })
}

fn stem_of(p: &Path) -> String {
    spelled(&crate::xtra_bundle::base(p).to_string_lossy())
}

/// One spelling for a path however the app wrote it (the game folder setting can mix / and \).
fn spelled(path: &str) -> String {
    path.to_lowercase().replace('/', "\\")
}

/// A merged pack's name as a file name: letters, digits, spaces, and - _ + . kept, the rest dropped.
fn file_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| c.is_alphanumeric() || " -_+.".contains(*c)).collect();
    let n = n.trim().trim_matches('.').to_string();
    if n.is_empty() { "Merged sounds".into() } else { n }
}

/// Whether the file is still the merged pack this record was saved for, not another mod under its name. A record without a fingerprint has to make exactly what the file holds.
fn still_ours(file: &Path, record: &serde_json::Value, game: impl FnOnce() -> GameList) -> bool {
    match record.get("sha256") {
        Some(was) => was.as_str().is_some_and(|was| is_file(file, was)),
        None => match_entries(file, record, game).is_some(),
    }
}

fn is_file(file: &Path, sha256: &str) -> bool {
    crate::xtra_update::sha256_file(file).is_ok_and(|now| now == sha256)
}

fn match_entries(file: &Path, record: &serde_json::Value, game: impl FnOnce() -> GameList) -> Option<()> {
    let from = record["sources"].as_array()?.iter().map(|s| source_now(s.as_str()?)).collect::<Option<Vec<_>>>()?;
    let src = sources(&from);
    if src.len() != from.len() || src.len() < 2 { return None; }
    let mut picks: Picks = serde_json::from_value(record["picks"].clone()).ok()?;
    for path in picks.values_mut().flat_map(|m| m.values_mut()) {
        *path = source_now(path)?;
        index_of(&src, path)?;
    }
    let keys: Vec<_> = by_key(&src).into_iter().collect();
    let stamp = crate::xtra_copy::stamp(file)?;
    let listed = crate::xtra_details_direct::pak_list_first(file).ok()?;
    if listed.mount_point != "../../../" || listed.files.len() != keys.len() { return None; }
    let mut paths: std::collections::HashSet<_> = listed.files.into_iter().map(|entry| entry.path).collect();
    let game = if keys.iter().any(|(k, who)| who.len() > 1 && k.ends_with(".bnk")) { game() } else { GameList::default() };
    let fresh = |pak: &Path, inner: &str| read_entry(pak, inner).map(Arc::new);
    for (key, who) in keys {
        let (path, bytes) = merged_file(key, &who, &src, &picks, &game, &fresh).ok()?;
        if !paths.remove(&path) || read_entry(file, &path)? != bytes { return None; }
    }
    (paths.is_empty() && crate::xtra_copy::stamp(file)? == stamp).then_some(())
}

/// A record's picks, each by its source's file now.
fn picks_now(record: &serde_json::Value) -> Option<Picks> {
    Some(record["picks"].as_object()?.iter().map(|(k, m)| (k.clone(), m.as_object().into_iter().flatten()
        .filter_map(|(id, s)| Some((id.clone(), source_now(s.as_str()?)?))).collect())).collect())
}

fn pak_in(mods_dir: &Path, name: &str) -> PathBuf {
    mods_dir.join(format!("{}{SUFFIX}.pak", file_name(name)))
}

fn name_taken(name: &str) -> String {
    format!("A mod named {} is already in the mods folder. Pick another name.", file_name(name))
}

const OPEN: &str = "Close the game first. It holds the sound files while it runs.";

/// Where a merged pack went, and what else there is to say.
struct Placed {
    dest: PathBuf,
    note: Option<String>,
}

/// Puts a finished pack in the mods folder and saves its picks, inside the caller's mutation gate. A failure leaves both as they were.
/// `replace`: the merged pack being changed. It only goes while `ours` says its file is still that pack, else it stays and the new one gets a name of its own.
fn place(part: &Path, mods_dir: &Path, name: &str, replace: Option<&Path>, saved: &Path, record: Store, ours: &dyn Fn(&Path, &serde_json::Value) -> bool) -> Result<Placed, String> {
    // two merges at once: the second one's list would lack the first one's picks
    static SAVING: Mutex<()> = Mutex::new(());
    let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let opened = open_store(saved)?;
    place_with(part, mods_dir, name, replace, saved, record, ours, opened)
}

fn place_with(part: &Path, mods_dir: &Path, name: &str, replace: Option<&Path>, saved: &Path, mut record: Store, ours: &dyn Fn(&Path, &serde_json::Value) -> bool, opened: Opened) -> Result<Placed, String> {
    use crate::xtra_bundle::{mains, move_new, same_name};
    let Opened { mut store, before, damaged } = opened;
    // it can have been turned on or off while the pack was made
    let replace = replace.and_then(|r| if r.is_file() { Some(r.to_path_buf()) } else { mains(r).into_iter().find(|p| p.is_file()) });
    let mut own = replace.as_deref().filter(|r| store.get(&stem_of(r)).is_some_and(|e| ours(r, e)));
    let taken = |d: &Path, own: Option<&Path>| mains(d).iter().any(|p| p.exists() && !own.is_some_and(|o| same_name(o, p)));
    let (mut name, mut dest) = (name.to_string(), pak_in(mods_dir, name));
    if taken(&dest, own) {
        if !replace.as_deref().is_some_and(|r| stem_of(r) == stem_of(&dest)) {
            return Err(name_taken(&name));
        }
        own = None;
        name = (2..).map(|n| format!("{} {n}", file_name(&name))).find(|n| !taken(&pak_in(mods_dir, n), None)).unwrap();
        dest = pak_in(mods_dir, &name);
    }
    let left = replace.as_deref().filter(|_| own.is_none()).map(|r| {
        let old = file_label(&r.to_string_lossy());
        format!("{old} may be a different mod now, so it was left as it is, and your new picks were saved as {}. Turn {old} off to hear them.", file_name(&name))
    });

    // the picks first: a pack without them could never be changed again
    record.insert("name".into(), name.into());
    record.insert("sha256".into(), crate::xtra_update::sha256_file(part)?.into());
    store.insert(stem_of(&dest), record.into());
    let save = |store: &Store| crate::xtra_datadir::write_atomic(saved, &serde_json::Value::Object(store.clone()).to_string());
    save(&store).map_err(|e| format!("The picks could not be saved, so nothing was changed ({e})"))?;
    let swapped = if crate::xtra_lock::game_open() {
        Err(OPEN.to_string())
    } else {
        let moved = if own.is_some_and(|o| same_name(o, &dest)) { std::fs::rename(part, &dest) } else { move_new(part, &dest) };
        moved.map_err(|e| format!("Could not put the merged sounds in place ({e})."))
    };
    if let Err(e) = swapped {
        let back = match before { Some(b) => crate::xtra_datadir::write_atomic_bytes(saved, &b), None => std::fs::remove_file(saved) };
        let failed = back.err().map(|err| {
            log::warn!("[sounds] the saved picks could not be put back: {err}");
            format!("The saved picks could not be restored ({err}).")
        });
        return Err([Some(e), failed, damaged].into_iter().flatten().collect::<Vec<_>>().join(" "));
    }
    let mut stays = None;
    if let Some(old) = own.filter(|o| !same_name(o, &dest)) {
        if let Err(e) = std::fs::remove_file(old) {
            stays = Some(format!("The earlier {} could not be removed ({e}). Delete it in your Library, or its sounds can play instead.", file_label(&old.to_string_lossy())));
        } else if stem_of(old) != stem_of(&dest) {
            store.remove(&stem_of(old)); // renamed, so its old record goes with it
            if let Err(e) = save(&store) {
                log::warn!("[sounds] the record of the renamed pack stays: {e}");
            }
        }
    }
    let notes: Vec<String> = [left, stays, damaged].into_iter().flatten().collect();
    Ok(Placed { dest, note: (!notes.is_empty()).then(|| notes.join(" ")) })
}

#[derive(serde::Serialize)]
pub struct Made {
    pub path: String,
    /// the originals that hold only sounds and are on: the app switches them off
    pub turn_off: Vec<String>,
    pub note: Option<String>,
}

/// builds the merged pack in ~mods, replacing an older merged pack being changed when given
#[tauri::command]
pub async fn sound_merge_make(paths: Vec<String>, picks: Picks, name: String, replace: Option<String>,
    state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Made, String> {
    let paks = paks_of(&state).ok_or("The game folder is not set.")?;
    tauri::async_runtime::spawn_blocking(move || {
        if crate::xtra_lock::game_open() {
            return Err(OPEN.to_string());
        }
        let src = sources(&paths);
        if src.len() < 2 {
            return Err("Pick two or more sound mods.".into());
        }
        if let Some(gone) = paths.iter().find(|p| index_of(&src, p).is_none()) {
            return Err(format!("{} could not be read, so nothing was merged and no mod was turned off. Open Merge sounds again.", file_label(gone)));
        }
        let keys: Vec<(&String, Vec<usize>)> = by_key(&src).into_iter().collect();
        // only a bank of two or more mods is built over the game's
        let game = if keys.iter().any(|(k, who)| who.len() > 1 && k.ends_with(".bnk")) { GameList::of(&paks) } else { GameList::default() };
        let mods_dir = paks.join("~mods");
        let dest = pak_in(&mods_dir, &name);
        let saved = store_path();
        let (known, _) = read_store(&saved).unwrap_or_default();
        let replace = replace.map(PathBuf::from).filter(|r| r.parent().is_some_and(|d| stem_of(d) == stem_of(&mods_dir)) && known.contains_key(&stem_of(r)));
        // 6: never over another mod of that name, unless it is the merged pack being changed (on or off)
        let changing = replace.as_deref().is_some_and(|r| stem_of(r) == stem_of(&dest));
        if !changing && (dest.exists() || !crate::xtra_bundle::other_mains(&dest).is_empty()) {
            return Err(name_taken(&name));
        }
        // written beside it, then swapped in: a failed build never leaves half a pak where the game loads it
        let part = dest.with_extension(format!("{}-{}.pak.part", std::process::id(), rand_id()));
        let made = pack_each(&part, keys.len(), |i| merged_file(keys[i].0, &keys[i].1, &src, &picks, &game, &read_once).map(|(p, b)| (p, Cow::Owned(b))))
            .map_err(|e| format!("Could not pack the merged sounds: {e}"))
            // building the pak takes a while: the gate and the game, right before the swap
            .and_then(|_| crate::xtra_mutation::edit())
            .and_then(|g| { crate::xtra_identity::upstream_guard()?; if crate::xtra_lock::game_open() { Err(OPEN.to_string()) } else { Ok(g) } })
            .and_then(|_gate| {
                // what was picked, by source path, so its details can open the window again
                let real = |p: &Path| crate::xtra_bundle::base(p).to_string_lossy().to_string();
                let by_source: Store = picks.iter().map(|(k, m)| (k.clone(), serde_json::json!(
                    m.iter().filter_map(|(id, p)| Some((id.clone(), real(&src[index_of(&src, p)?].path)))).collect::<BTreeMap<_, _>>()))).collect();
                let record = [("sources".into(), src.iter().map(|s| real(&s.path)).collect::<Vec<_>>().into()), ("picks".into(), by_source.into())].into_iter().collect();
                place(&part, &mods_dir, &name, replace.as_deref(), &saved, record, &|file, record| still_ours(file, record, || GameList::of(&paks)))
            });
        let placed = made.inspect_err(|_| { let _ = std::fs::remove_file(&part); })?;
        cache().lock().unwrap().clear();
        Ok(Made {
            path: placed.dest.to_string_lossy().to_string(),
            note: placed.note,
            turn_off: src.iter().filter(|s| s.only_sounds && s.path.extension().is_some_and(|x| x.eq_ignore_ascii_case("pak"))).map(|s| s.path.to_string_lossy().to_string()).collect(),
        })
    }).await.map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
pub struct MergeInfo {
    pub name: String,
    /// the sources as they are now (on or off); a deleted one is left out
    pub sources: Vec<String>,
    /// sound key -> media id -> source path as it is now
    pub picks: BTreeMap<String, BTreeMap<String, String>>,
}

/// a mod's pak with its sound files keyed to the pak's own spelling; only banks clash, but a merged pack carries the .wem files too
#[derive(Clone)]
struct Banks {
    path: String,
    banks: BTreeMap<String, String>,
    single: bool,
}

/// Err when the pak's file list cannot be read.
fn banks_of(path: &str) -> Result<Banks, String> {
    let p = Path::new(path);
    let files = crate::xtra_conflicts::files_cached(p, None, || crate::xtra_details_direct::pak_names(Path::new(path)))?;
    let banks = files.iter().filter_map(|f| Some((sound_key(f)?, f.clone()))).collect();
    Ok(Banks { path: path.into(), banks, single: !crate::xtra_bundle::companion(p, "utoc").exists() })
}

/// Sound mods that use the same bank: the game loads one copy of it, so only one of them plays.
#[derive(serde::Serialize, Debug)]
pub struct BankClash {
    pub mods: Vec<String>,
    /// the ones Merge sounds would put together (two or more, else none)
    pub merge: Vec<String>,
}

/// strips a priority suffix, only a long number the app writes, so Voice_2 and Voice_20261201 stay as they are
fn unranked(stem: &str) -> &str {
    let Some(mut s) = stem.strip_suffix("_p") else { return stem };
    // nines, 1 then nines, or a priority between: what the app writes (a date like 20261201 is part of the name)
    while let Some((head, _)) = s.rsplit_once('_').filter(|(h, n)| !h.is_empty() && n.len() >= 7 && crate::xtra_conflicts::is_rank_number(n.strip_prefix('1').filter(|r| r.starts_with('9')).unwrap_or(n))) {
        s = head;
    }
    s
}

/// for each bank a freshly enabled mod shares with mods on, a clash unless the bytes match or a merged pack already on plays both
fn clashes(fresh: &[Banks], on: &[Banks], packs: &[(String, Vec<String>)], same: impl Fn(&Banks, &Banks, &str) -> bool) -> Vec<(Vec<String>, Vec<Banks>)> {
    let stem = |b: &Banks| stem_of(Path::new(&b.path));
    let merged = |a: &str, b: &str| packs.iter().any(|(pack, from)| [a, b].into_iter().map(unranked)
        .all(|x| unranked(pack) == x || from.iter().any(|f| unranked(f) == x)));
    let mut by_bank: BTreeMap<String, Vec<Banks>> = BTreeMap::new();
    for f in fresh {
        for o in on.iter().filter(|o| stem(o) != stem(f) && !merged(&stem(f), &stem(o))) {
            for k in f.banks.keys().filter(|k| !k.ends_with(".wem") && o.banks.contains_key(*k) && !same(f, o, k)) {
                let group = by_bank.entry(k.clone()).or_default();
                for m in [f, o] {
                    if !group.iter().any(|x| stem(x) == stem(m)) {
                        group.push(m.clone());
                    }
                }
            }
        }
    }
    let mut out: Vec<(Vec<String>, Vec<Banks>)> = Vec::new();
    let names = |g: &[Banks]| { let mut n: Vec<String> = g.iter().map(|m| stem(m)).collect(); n.sort(); n };
    for (key, group) in by_bank {
        match out.iter_mut().find(|(_, g)| names(g) == names(&group)) {
            Some((keys, _)) => keys.push(key),
            None => out.push((vec![key], group)),
        }
    }
    out
}

/// which of these mods can merge: one stays out when that would cost a sound, such as another game version's bank or a conflict with a mod that is on
fn mergeable(group: &[Banks], keys: &[String], on: &[Banks], read: impl Fn(&Banks, &str) -> Option<Arc<Vec<u8>>>, game: impl Fn(&str) -> Option<Arc<Vec<u8>>>, same: impl Fn(&Banks, &Banks, &str) -> bool) -> Vec<String> {
    // a mod's bank against the game's: None if the game lacks it or it cannot be read, else whether it changes sounds, Err for another version
    let against = |m: &Banks, k: &str| -> Option<Result<bool, ()>> {
        let g = game(k)?;
        let gm = media(&g).ok()?;
        let b = read(m, k)?;
        Some(changes(&gm, &b).map(|c| !c.is_empty()).map_err(|_| ()))
    };
    // two mods that each change which sounds a shared bank plays cannot merge: one route would drop the other's new sounds
    let routes_clash = |with: &[&Banks]| {
        let shared: std::collections::BTreeSet<&String> = with.iter().flat_map(|w| w.banks.keys()).filter(|k| !k.ends_with(".wem") && with.iter().filter(|o| o.banks.contains_key(*k)).count() > 1).collect();
        shared.into_iter().any(|k| {
            let stock = game(k).and_then(|g| section(&g, b"HIRC").map(|h| h.to_vec()));
            let mut own: Vec<Vec<u8>> = with.iter().filter(|w| w.banks.contains_key(k)).filter_map(|w| read(w, k)).filter_map(|b| section(&b, b"HIRC").map(|h| h.to_vec())).filter(|h| Some(h) != stock.as_ref()).collect();
            own.sort();
            own.dedup();
            own.len() > 1
        })
    };
    let best = keys.iter().map(|key| {
        let mut with: Vec<&Banks> = group.iter().filter(|m| m.single && against(m, key) == Some(Ok(true))).collect();
        loop {
            let before = with.len();
            // a stream folds into the row of a bank sound with its number, so only mods that change that sound can be picked for it
            let pickers = |id: u32| -> Option<Vec<&str>> {
                let shared: std::collections::BTreeSet<&String> = with.iter().flat_map(|w| w.banks.keys()).filter(|k| !k.ends_with(".wem") && with.iter().filter(|o| o.banks.contains_key(*k)).count() > 1).collect();
                shared.into_iter().find_map(|k| {
                    let gm = game(k)?;
                    let gm = media(&gm).ok()?;
                    let by: Vec<&str> = with.iter().filter(|w| w.banks.contains_key(k))
                        .filter(|w| read(w, k).is_some_and(|b| changes(&gm, &b).is_ok_and(|c| c.contains_key(&id)))).map(|w| w.path.as_str()).collect();
                    (by.len() > 1).then_some(by)
                })
            };
            let keeps = |m: &Banks, k: &String| {
                let inside = with.iter().filter(|o| o.path != m.path && o.banks.contains_key(k));
                // a bank only one mod has goes in whole; a folded stream can be picked only from mods that change its bank sound
                let stream = || match pickers(wem_id(k)) {
                    None => true,
                    Some(by) => inside.clone().chain([&m]).filter(|o| o.path == m.path || !same(m, o, k)).all(|o| by.contains(&o.path.as_str())),
                };
                let fits = inside.clone().next().is_none() || if k.ends_with(".wem") { inside.clone().all(|o| same(m, o, k)) || stream() } else { match game(k) {
                    Some(_) => against(m, k) != Some(Err(())),
                    None => inside.clone().all(|o| same(m, o, k)),
                } };
                // even one made for another game version may still play the sounds it has
                (k == key || fits) && !on.iter().any(|o| o.path != m.path && o.banks.contains_key(k) && !with.iter().any(|w| w.path == o.path) && !same(m, o, k))
            };
            // every bank, the shared one too: a mod that is on with it (a merged pack, one too old to merge) would be played over
            with = with.iter().copied().filter(|m| m.banks.keys().all(|k| keeps(m, k))).collect();
            if with.len() == before {
                break;
            }
        }
        if routes_clash(&with) { Vec::new() } else { with }
    }).max_by_key(|w| w.len()).unwrap_or_default();
    if best.len() > 1 { best.into_iter().map(|m| m.path.clone()).collect() } else { Vec::new() }
}

/// The clashes left to say: one whose mods all go into another one's Merge is said by that one (its Merge plays them all).
fn covered(found: Vec<BankClash>) -> Vec<BankClash> {
    let inside = |c: &BankClash, o: &BankClash| !std::ptr::eq(c, o) && c.mods.iter().all(|m| o.merge.contains(m));
    let keep: Vec<bool> = found.iter().map(|c| !found.iter().any(|o| inside(c, o))).collect();
    found.into_iter().zip(keep).filter(|(_, k)| *k).map(|(c, _)| c).collect()
}

/// the fresh mods that share a bank with a mod that is on; reads only file lists, and strict fails the check on an unreadable list
#[tauri::command]
/// `strict`: a fresh mod whose file list cannot be read fails the check (the toast's Merge click), else it is left out.
pub async fn sound_bank_clashes(fresh: Vec<String>, on: Vec<String>, strict: Option<bool>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<BankClash>, String> {
    let paks = paks_of(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let read: Vec<Result<Banks, String>> = fresh.iter().map(|p| banks_of(p)).collect();
        if strict.unwrap_or(false) {
            if let Some(Err(e)) = read.iter().find(|r| r.is_err()) {
                return Err(format!("A mod's file list could not be read: {e}"));
            }
        }
        let fresh: Vec<Banks> = read.into_iter().flatten().filter(|b| b.banks.keys().any(|k| !k.ends_with(".wem"))).collect();
        if fresh.is_empty() {
            return Ok(Vec::new()); // no sound mod among them: no other file list is read
        }
        let on: Vec<Banks> = on.iter().filter_map(|p| banks_of(p).ok()).filter(|b| !b.banks.is_empty()).collect();
        let packs: Vec<(String, Vec<String>)> = read_store(&store_path()).unwrap_or_default().0.iter()
            .filter(|(pack, _)| on.iter().any(|o| unranked(&stem_of(Path::new(&o.path))) == unranked(pack)))
            .map(|(pack, e)| (pack.clone(), e["sources"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(spelled).collect()))
            .collect();
        // each bank read once in this call: a loadout turns several on, each compared with every one that is on
        let seen: Mutex<HashMap<(String, String), Option<Arc<Vec<u8>>>>> = Mutex::default();
        let once = |pak: &Path, inner: &str| {
            let id = (pak.to_string_lossy().to_lowercase(), inner.to_string());
            if let Some(b) = seen.lock().unwrap().get(&id) {
                return b.clone();
            }
            let b = read_entry(pak, inner).map(Arc::new);
            seen.lock().unwrap().insert(id, b.clone());
            b
        };
        let read = |m: &Banks, key: &str| once(Path::new(&m.path), &m.banks[key]);
        // a bank that cannot be read counts as another version: the names alone say the game loads one of them
        let same = |a: &Banks, b: &Banks, key: &str| once(Path::new(&a.path), &a.banks[key]).is_some_and(|x| once(Path::new(&b.path), &b.banks[key]) == Some(x));
        let groups = clashes(&fresh, &on, &packs, same);
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let game = paks.map(|p| game_files(&p)).unwrap_or_default();
        let found: Vec<BankClash> = groups.into_iter().map(|(keys, g)| BankClash {
            merge: mergeable(&g, &keys, &on, read, |k| game.get(k).and_then(|(p, e)| once(p, e)), same),
            mods: g.into_iter().map(|m| m.path).collect(),
        }).collect();
        Ok(covered(found))
    }).await.map_err(|e| e.to_string())?
}

/// The window closed: the banks it read are let go.
#[tauri::command]
pub fn sound_merge_done() {
    cache().lock().unwrap().clear();
}

/// a saved source's file now, on or off; an older save kept the .pak name for a source that was off, which is that very file
fn source_now(stem: &str) -> Option<String> {
    crate::xtra_bundle::mains(Path::new(&format!("{stem}.pak"))).into_iter().chain([format!("{stem}.bak_repak").into()])
        .find(|p| p.is_file()).map(|p| p.to_string_lossy().to_string())
}

/// For a merged pack (its details): what it was made from, to open the window again. None for any other mod.
#[tauri::command]
pub async fn sound_merge_info(path: String) -> Option<MergeInfo> {
    tauri::async_runtime::spawn_blocking(move || info_of(&store_path(), Path::new(&path))).await.ok().flatten()
}

fn info_of(saved: &Path, path: &Path) -> Option<MergeInfo> {
    let (store, _) = read_store(saved).ok()?;
    let entry = store.get(&stem_of(path))?;
    // saved without a fingerprint it still opens: Change picks looks before it replaces anything
    if entry["sha256"].as_str().is_some_and(|was| !is_file(path, was)) {
        return None;
    }
    let sources: Vec<String> = entry["sources"].as_array()?.iter().filter_map(|s| source_now(s.as_str()?)).collect();
    Some(MergeInfo { name: entry["name"].as_str().unwrap_or_default().to_string(), sources, picks: picks_now(entry)? })
}

/// removes the earlier automatic merger's pak folder and setting, once, when the game is closed
#[tauri::command]
pub fn sound_merge_cleanup(state: State<'_, Arc<Mutex<crate::AppState>>>) {
    let Some(paks) = paks_of(&state) else { return };
    let old = paks.join("~mods").join(".repakxtra-sounds");
    let gate = crate::xtra_mutation::edit();
    if old.exists() && gate.is_ok() && !crate::xtra_lock::game_open() {
        let _ = std::fs::remove_dir_all(old);
    }
    let _ = std::fs::remove_file(crate::app_dir().join("sound-merge.json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sound of the .pak files in REPAKXTRA_SOUNDS (split by |) read and packed again, here and by the tool.
    #[test]
    #[ignore = "needs sound mods and the tool"]
    fn sounds_are_read_and_packed_as_the_tool_does() {
        let Ok(list) = std::env::var("REPAKXTRA_SOUNDS") else { return };
        assert!(crate::xtra_native_route::enabled());
        let key = crate::xtra_iostore_read::aes_key();
        let dir = tempfile::tempdir().unwrap();
        let theirs = |pak: &Path, inner: &str| {
            let out = dir.path().join("one.bin");
            let req = serde_json::json!({ "action": "extract_pak_file", "file_path": pak.to_string_lossy(), "internal_path": inner, "output_path": out.to_string_lossy(), "aes_key": AES_KEY_HEX });
            uasset_toolkit::invoke_json(&req.to_string()).unwrap();
            std::fs::read(&out).unwrap()
        };
        let ms = |at: std::time::Instant| at.elapsed().as_secs_f64() * 1e3;
        let mid = |v: &mut Vec<f64>| { v.sort_by(f64::total_cmp); format!("{:.1} ms ({:.1} to {:.1})", v[v.len() / 2], v[0], v[v.len() - 1]) };
        for pak in list.split('|').map(Path::new) {
            let names: Vec<String> = crate::xtra_details_direct::pak_names(pak).unwrap().into_iter().filter(|n| sound_key(n).is_some()).take(40).collect();
            let (mut tool, mut here, mut packed, mut ours) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut files = Vec::new();
            for _ in 0..6 {
                let at = std::time::Instant::now();
                let a: Vec<Vec<u8>> = names.iter().map(|n| theirs(pak, n)).collect();
                tool.push(ms(at));
                let at = std::time::Instant::now();
                let b: Vec<Vec<u8>> = names.iter().map(|n| crate::xtra_pak_index::file(pak, &key, n).unwrap_or_else(|| panic!("{n}"))).collect();
                here.push(ms(at));
                assert!(a == b, "{} reads another way", pak.display());
                files = names.iter().map(|n| format!("Marvel/Content/Sounds/{}", n.trim_start_matches('/'))).zip(b).collect();
                let (t, o) = (dir.path().join("t.pak"), dir.path().join("o.pak"));
                let at = std::time::Instant::now();
                let entries: Vec<(String, String)> = files.iter().enumerate().map(|(i, (p, b))| { let f = dir.path().join(i.to_string()); std::fs::write(&f, b).unwrap(); (p.clone(), f.to_string_lossy().into_owned()) }).collect();
                uasset_toolkit::create_pak(&t.to_string_lossy(), entries, Some("../../../"), Some(0), Some(AES_KEY_HEX)).unwrap();
                packed.push(ms(at));
                let at = std::time::Instant::now();
                pack(&o, &files).unwrap();
                ours.push(ms(at));
                assert!(std::fs::read(&t).unwrap() == std::fs::read(&o).unwrap(), "{} is packed another way", pak.display());
            }
            let size: usize = files.iter().map(|f| f.1.len()).sum();
            eprintln!("{}: {} sounds, {size} bytes, the same. read: tool {}, here {}. pack: tool {}, here {}", pak_name(pak), files.len(), mid(&mut tool), mid(&mut here), mid(&mut packed), mid(&mut ours));
        }
    }

    /// A bank of BKHD, DIDX, DATA and HIRC with these media (16-byte aligned, like the game's).
    fn bank(media: &[(u32, &[u8])], hirc: &[u8]) -> Vec<u8> {
        let (mut didx, mut data) = (Vec::new(), Vec::new());
        for (id, d) in media {
            data.resize(data.len().div_ceil(16) * 16, 0);
            didx.extend_from_slice(&id.to_le_bytes());
            didx.extend_from_slice(&(data.len() as u32).to_le_bytes());
            didx.extend_from_slice(&(d.len() as u32).to_le_bytes());
            data.extend_from_slice(d);
        }
        let mut out = Vec::new();
        for (tag, body) in [(b"BKHD", &b"hdr!"[..]), (b"DIDX", &didx), (b"DATA", &data), (b"HIRC", hirc)] {
            out.extend_from_slice(tag);
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(body);
        }
        out
    }

    fn merged(game: &[u8], mods: &[Vec<u8>], picks: &[(u32, usize)]) -> Vec<u8> {
        let gm = media(game).unwrap();
        let ch: Vec<_> = mods.iter().map(|m| changes(&gm, m).unwrap()).collect();
        let hircs: Vec<_> = mods.iter().map(|m| section(m, b"HIRC").filter(|h| Some(*h) != section(game, b"HIRC"))).collect();
        build_bank(game, &ch, &hircs, &picks.iter().copied().collect()).unwrap()
    }

    #[test]
    fn two_mods_on_one_bank_both_play() {
        let game = bank(&[(1, b"one"), (2, b"two"), (3, b"three")], b"h");
        let a = bank(&[(1, b"AAA"), (2, b"two"), (3, b"three")], b"h");     // changes sound 1
        let b = bank(&[(1, b"one"), (2, b"two"), (3, b"BBBBB")], b"h");     // changes sound 3
        let out = merged(&game, &[a, b], &[]);
        assert_eq!(media(&out).unwrap(), vec![(1, &b"AAA"[..]), (2, &b"two"[..]), (3, &b"BBBBB"[..])]);
        assert_eq!(section(&out, b"BKHD"), Some(&b"hdr!"[..]));
    }

    #[test]
    fn a_pick_decides_a_sound_both_change() {
        let game = bank(&[(1, b"one"), (2, b"two"), (3, b"three")], b"h");
        let low = bank(&[(1, b"low1"), (2, b"low2"), (3, b"three")], b"hL");
        let high = bank(&[(1, b"high1"), (2, b"high2"), (3, b"three")], b"hH");
        // without picks the higher priority mod wins both, with its HIRC
        let out = merged(&game, &[low.clone(), high.clone()], &[]);
        assert_eq!(media(&out).unwrap()[..2], [(1, &b"high1"[..]), (2, &b"high2"[..])]);
        assert_eq!(section(&out, b"HIRC"), Some(&b"hH"[..]));
        // sound 1 and 2 picked from the lower mod: its versions, and its HIRC (it wins the most picks)
        let out = merged(&game, &[low, high], &[(1, 0), (2, 0)]);
        assert_eq!(media(&out).unwrap()[..2], [(1, &b"low1"[..]), (2, &b"low2"[..])]);
        assert_eq!(section(&out, b"HIRC"), Some(&b"hL"[..]));
    }

    #[test]
    fn a_loose_sound_is_only_given_when_one_pak_has_it() {
        const KEY: &str = "wwiseaudio/media/12/1234.wem";
        let at = |pak: &str| (PathBuf::from(pak), "Media/12/1234.wem".to_string());
        let game = |files: &[(&str, &str)]| GameList { files: Arc::new(files.iter().map(|(k, pak)| (k.to_string(), at(pak))).collect()), ..Default::default() };
        let one = game(&[(KEY, "a.pak"), ("wwiseaudio/media/12/41234.wem", "a.pak"), ("wwiseaudio/1234.wem", "a.pak")]);
        assert_eq!(one.media("1234"), Some(&at("a.pak")));
        assert_eq!(one.media("5"), None);
        assert_eq!(game(&[(KEY, "a.pak"), ("wwiseaudio/media/13/1234.wem", "a.pak")]).media("1234"), None, "two places");
        assert_eq!(GameList { again: Arc::new([KEY.to_string()].into()), ..game(&[(KEY, "a.pak")]) }.media("1234"), None, "two paks");
        assert_eq!(GameList { unread: Some("b.pak".into()), ..game(&[(KEY, "a.pak")]) }.media("1234"), None, "a pak that did not read may have a newer one");
    }

    #[test]
    fn a_listed_sound_that_cannot_be_read_stops_the_merge() {
        const KEY: &str = "wwiseaudio/bnk_sfx.bnk";
        let mods = ["A", "B"].map(|n| Source { path: format!("C:/m/{n}_9999999_P.pak").into(), sounds: [(KEY.to_string(), format!("Marvel/Content/WwiseAudio/{n}.bnk"))].into(), only_sounds: true });
        let paths = mods.iter().map(|m| m.path.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let listed = || GameList { files: Arc::new([(KEY.to_string(), ("C:/g/patch_1.pak".into(), "game".to_string()))].into()), ..Default::default() };
        let read = |bad: &'static str, broken: Option<Vec<u8>>| move |_: &Path, inner: &str| {
            let name = inner.rsplit('/').next().unwrap();
            if name == bad { return broken.clone().map(Arc::new) }
            Some(Arc::new(match name { "A.bnk" => bank(&[(1, b"AAA"), (2, b"two")], b"h"), "B.bnk" => bank(&[(1, b"one"), (2, b"BBB")], b"h"), _ => bank(&[(1, b"one"), (2, b"two")], b"h") }))
        };
        let both = |game: &GameList, read: Read| (plan_of(&paths, &mods, game, read, read).map(|p| p.notes.len()), merged_file(KEY, &[0, 1], &mods, &Picks::new(), game, read).map(|(_, b)| media(&b).unwrap().iter().map(|m| m.1.to_vec()).collect::<Vec<_>>()));
        assert_eq!(both(&listed(), &read("", None)), (Ok(0), Ok(vec![b"AAA".to_vec(), b"BBB".to_vec()])));
        for (bad, broken, says) in [("A.bnk", None, "in A could"), ("B.bnk", None, "in B could"), ("B.bnk", Some(b"BKHD\xff\xff\xff\xff".to_vec()), "in B could"), ("game", None, "patch_1.pak")] {
            let (plan, file) = both(&listed(), &read(bad, broken));
            assert!(plan.is_err_and(|e| e.contains(says)) && file.is_err_and(|e| e.contains(says)), "{bad}");
        }
        // a bank the game does not have goes in whole, but only when every list of the game was read
        assert_eq!(both(&GameList::default(), &read("", None)), (Ok(1), Ok(vec![b"one".to_vec(), b"BBB".to_vec()])));
        let (plan, file) = both(&GameList { unread: Some("C:/g/patch_2.pak".into()), ..Default::default() }, &read("", None));
        assert!(plan.is_err() && file.is_err());
        // nor from a pak below one that did not read, which may hold a newer copy
        let (plan, file) = both(&GameList { unread: Some("C:/g/patch_2.pak".into()), below: vec!["C:/g/patch_1.pak".into()], ..listed() }, &read("", None));
        assert!(plan.is_err_and(|e| e.contains("patch_2.pak")) && file.is_err_and(|e| e.contains("patch_2.pak")));
        // one mod's bank goes in whole, and is asked for the same way
        assert!(merged_file(KEY, &[1], &mods, &Picks::new(), &listed(), &read("B.bnk", None)).is_err());
    }

    #[test]
    fn the_games_sound_list_is_built_again_only_when_a_pak_changed() {
        let d = tempfile::tempdir().unwrap();
        let put = |pak: &str, names: &[&str]| crate::xtra_pak_write::save(&d.path().join(pak), "../../../", 0, names.iter().map(|n| Ok((format!("Marvel/Content/WwiseAudio/{n}"), Cow::Borrowed(&b"x"[..]))))).unwrap();
        let wwise = |names: &[&str]| put("pakchunkWwise-Windows.pak", names);
        wwise(&["bnk_a.bnk"]);
        let first = game_files(d.path());
        assert!(first.contains_key("wwiseaudio/bnk_a.bnk"));
        assert!(Arc::ptr_eq(&first, &game_files(d.path())), "the same paks: the same list");
        put("Patch_1.pak", &["bnk_a.bnk"]);
        let patched = game_files(d.path());
        assert!(patched["wwiseaudio/bnk_a.bnk"].0.ends_with("Patch_1.pak"), "a new patch wins");
        wwise(&["bnk_a.bnk", "bnk_longer_name.bnk"]);
        assert!(game_files(d.path()).contains_key("wwiseaudio/bnk_longer_name.bnk"), "a replaced pak is read again");
        // a pak that does not read: its list is never kept, and what it may hold stays unsure
        std::fs::write(d.path().join("Patch_2.pak"), b"not a pak").unwrap();
        let list = GameList::of(d.path());
        assert!(list.unread.is_some_and(|p| p.ends_with("Patch_2.pak")) && list.below.len() == 2);
        assert!(!Arc::ptr_eq(&list.files, &GameList::of(d.path()).files));
    }

    #[test]
    fn a_full_recording_shares_a_sounds_row_only_when_the_same_mods_change_both() {
        const BANK: &str = "wwiseaudio/bnk_sfx.bnk";
        const WEM: &str = "wwiseaudio/media/1.wem";
        // who changes sound 1 in the bank, and who has which full recording of it
        let plan = |start: &[&str], full: &[(&str, &str)]| {
            let names = ["A", "B", "C"];
            let mods: Vec<Source> = names.iter().map(|n| Source { path: format!("C:/m/{n}_9999999_P.pak").into(), only_sounds: true,
                sounds: start.contains(n).then_some(BANK).into_iter().chain(full.iter().any(|f| f.0 == *n).then_some(WEM)).map(|k| (k.to_string(), k.to_string())).collect() }).collect();
            let paths: Vec<String> = mods.iter().map(|m| m.path.to_string_lossy().into_owned()).collect();
            let game = GameList { files: Arc::new([(BANK.to_string(), ("C:/g/patch_1.pak".into(), BANK.to_string()))].into()), ..Default::default() };
            let read = |pak: &Path, inner: &str| {
                let who = file_label(&pak.to_string_lossy());
                Some(Arc::new(if inner == WEM { full.iter().find(|f| f.0 == who)?.1.as_bytes().to_vec() } else { bank(&[(1, if who == "patch_1" { b"one" } else { who.as_bytes() })], b"h") }))
            };
            let p = plan_of(&paths, &mods, &game, &read, &read).unwrap();
            let mut rows: Vec<(String, Vec<usize>, bool)> = p.banks.into_iter().flat_map(|b| { let key = b.key; b.sounds.into_iter().map(move |s| (key.clone(), s.has, s.stream.is_some())) }).collect();
            rows.sort();
            (rows, p.notes)
        };
        assert_eq!(plan(&["A", "B"], &[("A", "a"), ("B", "b")]), (vec![(BANK.into(), vec![0, 1], true)], vec![]), "one pick for both");
        let (rows, notes) = plan(&["A", "B"], &[("A", "a"), ("C", "c")]);
        assert_eq!(rows, [(BANK.into(), vec![0, 1], false), (WEM.into(), vec![0, 2], false)], "C's recording can still be picked");
        assert!(notes.len() == 1 && notes[0].contains("A and B") && notes[0].contains("A and C"), "{notes:?}");
        // a recording that comes along without a row is told
        for full in [&[("A", "a")][..], &[("A", "a"), ("C", "a")]] {
            let (rows, notes) = plan(&["A", "B"], full);
            assert_eq!(rows, [(BANK.into(), vec![0, 1], false)]);
            assert!(notes.len() == 1 && notes[0].contains("full recording"), "{notes:?}");
        }
        assert_eq!(plan(&["A", "B"], &[("A", "a"), ("B", "a")]).1, Vec::<String>::new(), "the same recording in both");
    }

    #[test]
    fn each_merged_file_is_written_before_the_next_is_made() {
        let d = tempfile::tempdir().unwrap();
        let on_disk = |i: usize| std::fs::read(d.path().join(i.to_string())).is_ok_and(|b| b == [i as u8; 10]);
        let made = staged(d.path(), 3, |i| {
            assert!((0..i).all(on_disk), "file {i} is made while an earlier one is only in memory");
            Ok((format!("{i}.bnk"), Cow::Owned(vec![i as u8; 10])))
        }).unwrap();
        assert_eq!(made.into_iter().map(|m| m.0).collect::<Vec<_>>(), ["0.bnk", "1.bnk", "2.bnk"]);
    }

    #[test]
    fn a_file_that_cannot_be_made_ends_the_packing_there() {
        let d = tempfile::tempdir().unwrap();
        let (to, asked) = (d.path().join("M.pak"), std::cell::RefCell::new(Vec::new()));
        let made = pack_each(&to, 3, |i| {
            asked.borrow_mut().push(i);
            if i == 1 { Err("sound 1 could not be read".into()) } else { Ok((format!("Marvel/Content/{i}.bnk"), Cow::Owned(vec![0; 10]))) }
        });
        assert_eq!((made, asked.into_inner(), to.exists()), (Err("sound 1 could not be read".into()), vec![0, 1], false));
    }

    #[test]
    fn the_size_limit_counts_sounds_added_to_an_empty_bank() {
        let game = b"BKHD\x04\0\0\0hdr!HIRC\x01\0\0\0h";
        let sounds = BTreeMap::from([(1, &b"one"[..])]);
        let build = |room| build_bank_in(room, game, std::slice::from_ref(&sounds), &[None], &BTreeMap::new());
        let whole = bank(&[(1, b"one")], b"h");
        assert_eq!(build(whole.len() as u64).unwrap(), whole);
        assert!(build(whole.len() as u64 - 1).is_err());
    }

    #[test]
    fn a_small_bank_that_unpacks_past_the_limit_is_not_built() {
        let game = bank(&[(1, b"one")], b"h");
        let sound = [7u8; 1000];
        // many numbers for the same bytes, as a damaged bank lists them
        let many: BTreeMap<u32, &[u8]> = (1..=100).map(|id| (id, &sound[..])).collect();
        let build = |room: u64| build_bank_in(room, &game, std::slice::from_ref(&many), &[None], &BTreeMap::new());
        let whole = build(1 << 20).unwrap();
        assert_eq!(media(&whole).unwrap().len(), 100);
        assert!(build(whole.len() as u64).is_ok());
        assert!(build(whole.len() as u64 - 1).is_err());
        assert!(build(50_000).is_err());
    }

    /// A mods folder with a merged pack named Mix, its record and another pack's, and a new pack ready to go in.
    struct Shelf { dir: tempfile::TempDir }
    impl Shelf {
        fn new() -> Shelf {
            let s = Shelf { dir: tempfile::tempdir().unwrap() };
            std::fs::create_dir(s.dir.path().join("~mods")).unwrap();
            s.put("Mix", "the merged pack");
            s.put("Other", "another merged pack");
            s.save(&serde_json::json!({ s.key("Mix"): { "name": "Mix", "sources": [], "picks": {} }, s.key("Other"): { "name": "Other", "sources": [], "picks": { "k": { "1": "a" } } } }).to_string());
            std::fs::write(s.part(), "the new pack").unwrap();
            s
        }
        fn pak(&self, name: &str) -> PathBuf { self.dir.path().join("~mods").join(format!("{name}{SUFFIX}.pak")) }
        fn key(&self, name: &str) -> String { stem_of(&self.pak(name)) }
        fn part(&self) -> PathBuf { self.dir.path().join("~mods").join("new.pak.part") }
        fn saved(&self) -> PathBuf { self.dir.path().join("sound-merges.json") }
        fn put(&self, name: &str, text: &str) { std::fs::write(self.pak(name), text).unwrap(); }
        fn save(&self, text: &str) { std::fs::write(self.saved(), text).unwrap(); }
        fn has(&self, name: &str) -> Option<String> { std::fs::read_to_string(self.pak(name)).ok() }
        fn records(&self) -> Store { serde_json::from_str(&std::fs::read_to_string(self.saved()).unwrap()).unwrap() }
        fn place(&self, name: &str, change: bool, ours: bool) -> Result<Placed, String> {
            place(&self.part(), &self.dir.path().join("~mods"), name, change.then(|| self.pak("Mix")).as_deref(), &self.saved(), Store::new(), &|_, _| ours)
        }
    }

    #[cfg(windows)]
    #[test]
    fn picks_that_cannot_be_read_or_saved_stop_the_merge_and_stay() {
        use std::os::windows::fs::OpenOptionsExt;
        // 0: nobody else may even read it, 1: they may read it and not replace it
        for share in [0, 1] {
            let s = Shelf::new();
            let before = std::fs::read(s.saved()).unwrap();
            let held = std::fs::OpenOptions::new().read(true).share_mode(share).open(s.saved()).unwrap();
            let e = s.place("Mix", true, true).err();
            drop(held);
            assert_eq!(s.has("Mix").as_deref(), Some("the merged pack"), "the pack of before stays with its picks, share {share}");
            assert_eq!(std::fs::read(s.saved()).unwrap(), before);
            assert!(e.is_some_and(|e| e.contains("nothing was changed")));
        }
    }

    #[test]
    fn starting_the_game_before_the_swap_keeps_the_pack_and_picks() {
        use crate::xtra_lock::test::{with, Game};
        let s = Shelf::new();
        let before = std::fs::read(s.saved()).unwrap();
        let error = with(vec![Game { started: Some(1), ..Default::default() }], || s.place("Mix", true, true)).err().unwrap();
        assert_eq!(error, OPEN);
        assert_eq!(s.has("Mix").as_deref(), Some("the merged pack"));
        assert_eq!(std::fs::read(s.saved()).unwrap(), before);
    }

    #[test]
    fn a_failed_swap_reports_when_the_picks_cannot_be_restored() {
        use crate::xtra_bundle::RACE;
        let s = Shelf::new();
        let (saved, dest) = (s.saved(), s.pak("New"));
        RACE.with(|r| *r.borrow_mut() = Some(Box::new(move |to| {
            if to == dest {
                std::fs::write(to, "another pack").unwrap();
                std::fs::remove_file(&saved).unwrap();
                std::fs::create_dir(&saved).unwrap();
            }
        })));
        let result = s.place("New", false, false);
        RACE.with(|r| *r.borrow_mut() = None);
        let error = result.err().unwrap();
        assert!(error.contains("Could not put") && error.contains("saved picks could not be restored"), "{error}");
        assert_eq!(s.has("New").as_deref(), Some("another pack"));
    }

    #[test]
    fn the_picks_put_back_after_a_failed_swap_are_the_ones_first_read() {
        let s = Shelf::new();
        let first = format!("  {}\n", std::fs::read_to_string(s.saved()).unwrap());
        s.save(&first);
        let opened = open_store(&s.saved()).unwrap();
        std::fs::remove_file(s.saved()).unwrap();
        let missing = s.dir.path().join("missing");
        let result = place_with(&s.part(), &missing, "New", None, &s.saved(), Store::new(), &|_, _| false, opened);
        assert!(result.is_err_and(|e| e.contains("Could not put")));
        assert_eq!(std::fs::read_to_string(s.saved()).ok(), Some(first));
    }

    #[test]
    fn a_mod_that_takes_the_name_before_the_swap_puts_the_picks_back() {
        let s = Shelf::new();
        let whole = std::fs::read(s.saved()).unwrap();
        assert_eq!(open_store(&s.saved()).unwrap().before, Some(whole.clone()));
        // another mod takes the name right before the swap, once the new picks are saved
        let saved = s.saved();
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = Some(Box::new(move |to| {
            assert!(std::fs::read_to_string(&saved).unwrap().contains("sha256"));
            std::fs::write(to, "somebody else's mod").unwrap();
        })));
        let failed = s.place("New", false, false).is_err();
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = None);
        assert!(failed && s.has("New").as_deref() == Some("somebody else's mod"));
        assert_eq!(std::fs::read(s.saved()).unwrap(), whole);
        std::fs::remove_file(s.saved()).unwrap();
        assert!(open_store(&s.saved()).unwrap().before.is_none(), "no file, none to put back");
    }

    #[test]
    fn a_damaged_list_of_picks_is_kept_beside_the_new_one() {
        let s = Shelf::new();
        let whole = std::fs::read_to_string(s.saved()).unwrap();
        let cut = &whole[..whole.len() / 2];
        s.save(cut);
        let made = s.place("New", false, false).unwrap();
        assert_eq!(std::fs::read_to_string(s.dir.path().join("sound-merges.json.damaged")).unwrap(), cut);
        assert!(made.note.is_some_and(|n| n.contains("sound-merges.json.damaged")));
        assert_eq!(s.records().len(), 1);
    }

    #[test]
    fn another_mod_under_a_merged_packs_name_is_never_replaced_or_deleted() {
        for title in ["Mix", "New"] {
            let s = Shelf::new();
            s.put("Mix", "somebody else's mod");
            let made = s.place(title, true, false).unwrap();
            assert_eq!(s.has("Mix").as_deref(), Some("somebody else's mod"), "{title}");
            let new = if title == "Mix" { "Mix 2" } else { title };
            assert_eq!((made.dest, s.has(new).as_deref()), (s.pak(new), Some("the new pack")));
            assert!(made.note.is_some_and(|n| n.contains("Mix") && n.contains(new)));
            assert!(s.records().contains_key(&s.key("Mix")) && s.records()[&s.key(new)]["name"] == new);
        }
    }

    #[test]
    fn a_pack_that_changes_keeps_the_other_packs_picks() {
        for title in ["Mix", "New"] {
            let s = Shelf::new();
            let made = s.place(title, true, true).unwrap();
            assert_eq!((made.dest, made.note, s.has(title).as_deref()), (s.pak(title), None, Some("the new pack")));
            let mut keys = vec![s.key(title), s.key("Other")];
            keys.sort();
            assert_eq!(s.records().keys().cloned().collect::<Vec<_>>(), keys, "one record a pack");
            assert_eq!(s.records()[&s.key("Other")]["picks"]["k"]["1"], "a");
            assert_eq!(s.has("Mix").is_some(), title == "Mix", "renamed, the old one goes");
        }
    }

    #[test]
    fn a_new_pack_never_goes_over_another_mod() {
        // off, too: turned on, it would have the same name
        for off in [false, true] {
            let s = Shelf::new();
            if off { std::fs::rename(s.pak("Other"), s.pak("Other").with_extension("bak_repak")).unwrap(); }
            let before = std::fs::read(s.saved()).unwrap();
            assert!(s.place("Other", true, true).is_err_and(|e| e.contains("already in the mods folder")));
            assert_eq!(std::fs::read(s.saved()).unwrap(), before);
            assert_eq!(s.has("Mix").as_deref(), Some("the merged pack"));
        }
        // a second file under the merged pack's name, one on and one off: both stay
        let s = Shelf::new();
        let off = s.pak("Mix").with_extension("bak_repak");
        std::fs::write(&off, "somebody else's mod").unwrap();
        assert_eq!(s.place("Mix", true, true).unwrap().dest, s.pak("Mix 2"));
        assert_eq!((s.has("Mix").as_deref(), std::fs::read(off).unwrap()), (Some("the merged pack"), b"somebody else's mod".to_vec()));
    }

    #[test]
    fn a_merged_pack_is_known_by_its_fingerprint_or_by_what_it_holds() {
        const BANK: &str = "Marvel/Content/WwiseAudio/bnk_sfx.bnk";
        const WEM: &str = "Marvel/Content/WwiseAudio/Media/1.wem";
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(format!("{n}.pak"));
        let put = |n: &str, files: &[(&str, Vec<u8>)]| pack(&at(n), &files.iter().map(|(p, b)| (p.to_string(), b.clone())).collect::<Vec<_>>()).unwrap();
        let sounds = |one: &[u8], two: &[u8], hirc: &[u8]| bank(&[(1, one), (2, two)], hirc);
        put("A", &[(BANK, sounds(b"A1", b"A2", b"hA")), (WEM, b"a".to_vec())]);
        put("B", &[(BANK, sounds(b"B1", b"B2", b"h")), (WEM, b"b".to_vec())]);
        let real = |n: &str| d.path().join(n).to_string_lossy().into_owned();
        let old = serde_json::json!({ "name": "Mix", "sources": [real("A"), real("B")], "picks": { "wwiseaudio/bnk_sfx.bnk": { "1": real("A"), "2": real("B") }, "wwiseaudio/media/1.wem": { "1": real("A") } } });
        put("Game", &[(BANK, sounds(b"01", b"02", b"h"))]);
        let game = || GameList { files: Arc::new([("wwiseaudio/bnk_sfx.bnk".into(), (at("Game"), BANK.into()))].into()), ..Default::default() };
        let ours = |record: &serde_json::Value| still_ours(&at("Mix"), record, game);
        let good = [(BANK, sounds(b"A1", b"B2", b"hA")), (WEM, b"a".to_vec())];
        let entry = |(p, b): (&str, Vec<u8>)| Ok((p.to_string(), Cow::Owned(b)));
        crate::xtra_pak_write::save(&at("Mix"), "../../../", 0, good.clone().into_iter().map(entry)).unwrap();
        assert!(ours(&old), "saved before packs had a fingerprint");
        let mut new = old.clone();
        new["sha256"] = "of another file".into();
        assert!(!ours(&new), "another file than the one saved, however alike");
        let mut unpicked = old.clone();
        unpicked["picks"] = serde_json::json!({});
        assert!(!ours(&unpicked), "every sound is one of its mods', and not as they merge");
        new["sha256"] = crate::xtra_update::sha256_file(&at("Mix")).unwrap().into();
        crate::xtra_pak_write::save(&at("Reordered"), "../../../", 0, good.clone().into_iter().rev().map(entry)).unwrap();
        assert!(still_ours(&at("Reordered"), &old, game), "the same entries in another order");
        assert!(!still_ours(&at("Reordered"), &new, game), "a saved fingerprint rules out even the same sounds");
        put("Mix", &[(BANK, sounds(b"A1", b"B2", b"h")), good[1].clone()]);
        assert!(!ours(&old), "another source's rules with the right sounds");
        for (why, files) in [("a sound of its own", vec![(BANK, sounds(b"A1", b"XX", b"hA")), good[1].clone()]), ("other picks", vec![(BANK, sounds(b"B1", b"B2", b"hA")), good[1].clone()]),
            ("another recording", vec![good[0].clone(), (WEM, b"x".to_vec())]), ("other rules", vec![(BANK, sounds(b"A1", b"B2", b"hX")), good[1].clone()]),
            ("a file more", vec![good[0].clone(), good[1].clone(), ("Marvel/Content/WwiseAudio/Media/9.wem", b"x".to_vec())]),
            ("a texture", vec![good[0].clone(), good[1].clone(), ("Marvel/Content/T.uasset", b"x".to_vec())]), ("a file less", vec![good[0].clone()])] {
            put("Mix", &files);
            assert!(!ours(&old), "{why}");
        }
        // its fingerprint is enough, also when a mod it was made from is gone
        new["sha256"] = crate::xtra_update::sha256_file(&at("Mix")).unwrap().into();
        assert!(ours(&new));
        let saved = d.path().join("sound-merges.json");
        let info = |record: &serde_json::Value| { std::fs::write(&saved, serde_json::json!({ stem_of(&at("Mix")): record }).to_string()).unwrap(); info_of(&saved, &at("Mix")).map(|i| i.sources.len()) };
        assert_eq!((info(&new), info(&old)), (Some(2), Some(2)));
        put("Mix", &[(BANK, sounds(b"X1", b"X2", b"h"))]);
        assert_eq!(info(&new), None, "another mod took the name: it was not merged from anything");
        put("Mix", &good);
        std::fs::remove_file(at("B")).unwrap();
        assert!(!ours(&old), "it could not be made again");
    }

    #[test]
    fn a_mod_for_another_game_version_is_found() {
        let game = bank(&[(1, b"one"), (2, b"two")], b"h");
        let old = bank(&[(1, b"OLD")], b"h");
        assert!(changes(&media(&game).unwrap(), &old).is_err());
        let ok = bank(&[(1, b"one"), (2, b"NEW")], b"h");
        assert_eq!(changes(&media(&game).unwrap(), &ok).unwrap().into_iter().collect::<Vec<_>>(), vec![(2, &b"NEW"[..])]);
    }

    #[test]
    fn pak_order_follows_unreal() {
        assert_eq!(pak_order("Patch_-Windows_1.1.4008108_P.pak"), 103);
        assert_eq!(pak_order("X_9999999_P.pak"), 3 + 100 * 10_000_000);
        assert!(pak_order("Skin_99999999_P.pak") > pak_order("Skin_999999999_P.pak"));
        assert!(pak_order(&format!("Merged{SUFFIX}.pak")) > pak_order("X_9999999_P.pak") && 100 * 20_000_000u64 < i32::MAX as u64);
        assert_eq!(pak_order("mod.pak"), 3);
        assert_eq!(pak_order("Mod_9999999_P.bak_repak"), pak_order("Mod_9999999_P.pak"));
        assert_eq!(pak_order("Mod_9999999_P.pak.bak_repak"), pak_order("Mod_9999999_P.pak"));
        // a source is found by its saved stem, both as this version saves it and as an older save wrote one that was off
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n).to_string_lossy().to_string();
        std::fs::write(p("X.pak.bak_repak"), "x").unwrap();
        assert_eq!([source_now(&p("X")), source_now(&p("X.pak")), source_now(&p("Y"))], [Some(p("X.pak.bak_repak")), Some(p("X.pak.bak_repak")), None]);
        std::fs::rename(p("X.pak.bak_repak"), p("X.pak")).unwrap();
        assert_eq!([source_now(&p("X")), source_now(&p("X.pak"))], [Some(p("X.pak")), None]);
    }

    #[test]
    fn a_fresh_mod_clashes_only_over_a_bank_another_one_plays_differently() {
        let m = |n: &str, banks: &[&str], single| Banks { path: format!(r"C:\~mods\{n}_9999999_P.pak"), banks: banks.iter().map(|b| (b.to_string(), b.to_string())).collect(), single };
        let stem = |n: &str| stem_of(Path::new(&m(n, &[], true).path));
        let on = || vec![m("A", &["x"], true), m("B", &["x", "y"], true), m("C", &["y"], true), m("D", &["z"], true), m("H", &["z"], false)];
        let run = |f: &[&str], packs: &[(String, Vec<String>)]| {
            let fresh: Vec<Banks> = on().into_iter().filter(|b| f.contains(&file_label(&b.path).as_str())).collect();
            clashes(&fresh, &on(), packs, |_, _, _| false).iter().map(|(_, g)| g.iter().map(|m| file_label(&m.path)).collect::<Vec<_>>().join("+")).collect::<Vec<_>>()
        };
        assert_eq!(run(&["A"], &[]), ["A+B"], "what was on before is not asked about: C stays out");
        assert_eq!(run(&["A", "C"], &[]), ["A+B", "C+B"], "a chain is two clashes: A and C share nothing");
        assert_eq!(run(&["B"], &[]), ["B+A", "B+C"]);
        // offered a merge: only single paks that both change the game's bank as it is now
        let game = bank(&[(1, b"one"), (2, b"two")], b"h");
        let version = |m: &Banks, k: &str| Some(Arc::new(match (file_label(&m.path).as_str(), k) {
            ("Old", _) | ("YOld", "y") => bank(&[(1, b"OLD")], b"h"),
            ("Same", _) | ("YStock", "y") => game.clone(),
            (n, _) => bank(&[(1, n.as_bytes()), (2, b"two")], b"h"),
        }));
        let same = |a: &Banks, b: &Banks, k: &str| version(a, k) == version(b, k);
        let mods = |n: &[&str]| n.iter().map(|n| m(n, if n.starts_with("Y") { &["x", "y"] } else { &["x"] }, *n != "H")).collect::<Vec<_>>();
        let offered = |n: &[&str]| { let g = mods(n); mergeable(&g, &["x".to_string()], &g, version, |_| Some(Arc::new(game.clone())), same).len() };
        // another mod that is on with its own version of y: merging Y1 and Y2 would play their y over it
        let (g, more) = (mods(&["Y1", "Y2"]), [mods(&["Y1", "Y2"]), vec![m("C", &["y"], true)]].concat());
        assert_eq!(mergeable(&g, &["x".to_string()], &more, version, |_| Some(Arc::new(game.clone())), same).len(), 0, "C would stop playing");
        // the same with a streamed sound: a .wem the merged pack carries plays over another mod's
        let (streamed, other) = (vec![m("A", &["x", "media/1.wem"], true), m("B", &["x"], true)], vec![m("C", &["media/1.wem"], true)]);
        let all = [streamed.clone(), other].concat();
        assert_eq!(mergeable(&streamed, &["x".to_string()], &all, version, |k| (k == "x").then(|| Arc::new(game.clone())), same).len(), 0, "C's streamed sound would stop playing");
        assert_eq!(clashes(&[m("W", &["media/1.wem"], true)], &all, &[], |_, _, _| false).len(), 0, "a .wem alone is no bank clash");
        // a bank the game lacks, in two versions: only one would be kept whole
        assert_eq!(mergeable(&g, &["x".to_string()], &g, version, |k| (k == "x").then(|| Arc::new(game.clone())), same).len(), 0);
        assert_eq!([offered(&["A", "B"]), offered(&["A", "Old"]), offered(&["A", "Same"]), offered(&["A", "H"]), offered(&["A", "B", "Old"])], [2, 0, 0, 0, 0]);
        // (A and B with Old on beside them: their pack would play over Old's x, which may still play some of its sounds)
        assert_eq!([offered(&["A", "Y1", "YOld"]), offered(&["Y1", "Y2"]), offered(&["YStock", "Y1"])], [0, 2, 2],
            "one whose version of another shared bank is too old stays out, and then Y1 too, as its y would play over YOld's. A stock copy comes along");
        // an old version of a bank the other one lacks goes in whole: no reason to keep the merge away
        let lone = [m("Y1", &["x", "y"], true), m("A", &["x"], true)];
        let lone_old = |m: &Banks, k: &str| if file_label(&m.path) == "Y1" && k == "y" { Some(Arc::new(bank(&[(1, b"OLD")], b"h"))) } else { version(m, k) };
        assert_eq!(mergeable(&lone, &["x".to_string()], &lone, lone_old, |_| Some(Arc::new(game.clone())), same).len(), 2);
        // two mods with a stream numbered like a bank sound they share fold into that row, so the row picks between their streams
        let folds = [m("F1", &["x", "media/1.wem"], true), m("F2", &["x", "media/1.wem"], true)];
        assert_eq!(mergeable(&folds, &["x".to_string()], &folds, version, |k| (k == "x").then(|| Arc::new(game.clone())), same).len(), 2);
        // a third with its own copy of the stream but not of that bank sound cannot be picked there: and being on, it blocks
        let f3 = |m: &Banks, k: &str| if file_label(&m.path) == "F3" && k == "x" { Some(Arc::new(bank(&[(1, b"one"), (2, b"F3")], b"h"))) } else { version(m, k) };
        let three = [folds.to_vec(), vec![m("F3", &["x", "media/1.wem"], true)]].concat();
        assert_eq!(mergeable(&three, &["x".to_string()], &three, f3, |k| (k == "x").then(|| Arc::new(game.clone())), |a, b, k| f3(a, k) == f3(b, k)).len(), 0);
        // a stream whose number both add to the bank they share folds too, into a row that picks between them
        let added = |m: &Banks, k: &str| if k == "x" { Some(Arc::new(bank(&[(1, b"one"), (2, b"two"), (7, file_label(&m.path).as_bytes())], b"h"))) } else { version(m, k) };
        let folds7 = [m("F1", &["x", "media/7.wem"], true), m("F2", &["x", "media/7.wem"], true)];
        assert_eq!(mergeable(&folds7, &["x".to_string()], &folds7, added, |k| (k == "x").then(|| Arc::new(game.clone())), |a, b, k| added(a, k) == added(b, k)).len(), 2);
        // both change which sounds the bank plays: only one way survives a merge, so none is offered
        let routed = |m: &Banks, _: &str| Some(Arc::new(bank(&[(1, file_label(&m.path).as_bytes()), (2, b"two")], format!("h-{}", file_label(&m.path)).as_bytes())));
        let pair = [m("R1", &["x"], true), m("R2", &["x"], true)];
        assert_eq!(mergeable(&pair, &["x".to_string()], &pair, routed, |_| Some(Arc::new(game.clone())), |_, _, _| false).len(), 0);
        // two versions of a streamed sound the game lacks: the window picks one, the bank edits both stay
        let wem = [m("S1", &["x", "media/9.wem"], true), m("S2", &["x", "media/9.wem"], true)];
        assert_eq!(mergeable(&wem, &["x".to_string()], &wem, version, |k| (k == "x").then(|| Arc::new(game.clone())), same).len(), 2);
        // two banks, the same mods: a bank the game lacks (used whole) does not hide one that merges
        let both = [m("P", &["nogame", "x"], true), m("Q", &["nogame", "x"], true)];
        let read = |m: &Banks, k: &str| Some(Arc::new(if k == "nogame" { bank(&[(1, b"same")], b"h") } else { bank(&[(1, file_label(&m.path).as_bytes()), (2, b"two")], b"h") }));
        assert_eq!(mergeable(&both, &["nogame".into(), "x".into()], &both, read, |k| (k == "x").then(|| Arc::new(game.clone())), |a, b, k| read(a, k) == read(b, k)).len(), 2);
        // a toast whose mods all go into another one's Merge is not said twice
        let c = |mods: &[&str], merge: &[&str]| BankClash { mods: mods.iter().map(|s| s.to_string()).collect(), merge: merge.iter().map(|s| s.to_string()).collect() };
        let left = covered(vec![c(&["A", "B"], &[]), c(&["A", "B", "C"], &["A", "B", "C"]), c(&["C", "D"], &[])]);
        assert_eq!(left.iter().map(|c| c.mods.join("+")).collect::<Vec<_>>(), ["A+B+C", "C+D"]);
        assert!(clashes(&[m("A", &["x"], true)], &on(), &[], |_, _, _| true).is_empty(), "the same bank twice plays the same");
        assert!(clashes(&[m("E", &["w"], true)], &on(), &[], |_, _, _| false).is_empty(), "a bank of its own");
        assert!(run(&["A"], &[(stem("B"), vec![stem("A")])]).is_empty(), "a merged pack and what it was made from");
        assert!(run(&["A"], &[(stem("D"), vec![stem("A"), stem("B")])]).is_empty(), "two sources of a merged pack that is on");
        assert!(run(&["A"], &[(stem("B").replace("_9999999_p", "_19999999_p"), vec![stem("A").replace("_9999999_p", "_99999999_p")])]).is_empty(), "both under a new priority");
        assert!((1..=7).map(crate::xtra_conflicts::digits).all(|n| unranked(&format!("voice_{n}_p")) == "voice"));
        assert_eq!(["m_19999999_9999999_p", "m_v2_9999999_p", "m_2", "_9_p", "voice_2_9999999_p"].map(unranked), ["m", "m_v2", "m_2", "_9", "voice_2"]);
        assert_eq!(unranked("voice_20261201_9999999_p"), "voice_20261201", "a date in the name stays");
    }

    #[test]
    fn names_and_ids() {
        assert_eq!(file_name("Merged: cosmic + minecraft"), "Merged cosmic + minecraft");
        assert_eq!(file_name("../.."), "Merged sounds");
        assert_eq!(wem_id("wwiseaudio/media/12/345.wem"), 345);
        assert_eq!(file_label(r"C:\m\minecraft_sfx_v7_9999999_P.pak"), "minecraft_sfx_v7");
        assert_eq!(file_label(r"C:\m\abc_v7.pak"), "abc_v7");
        assert_eq!(bank_name("wwiseaudio/bnk_sfx_1026001.bnk"), "bnk_sfx_1026001");
        assert_eq!(sound_key("Marvel/Content/WwiseAudio/bnk_X.bnk").as_deref(), Some("wwiseaudio/bnk_x.bnk"));
        assert_eq!(sound_key("WwiseAudio/Media/12/34.wem").as_deref(), Some("wwiseaudio/media/12/34.wem"));
        assert_eq!(sound_key("Marvel/Content/WwiseAudio/../../x.bnk"), None);
        assert_eq!(sound_key("Marvel/Content/Marvel/x.uasset"), None);
    }
}
