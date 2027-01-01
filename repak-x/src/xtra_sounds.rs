//! repakxtra: slot sounds replace the game's Wwise files in place, since pointing a Sound at a new file id crashed the game on its first play
//! A streamed sound gets the new file in the bank and in the Media folder for its language; where an event plays several at once, the others get 10 ms of silence

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::State;

use crate::xtra_container_write::MOST_HELD;
use crate::xtra_soundmerge::{bank_with, decode_wem, extract, game_files, media, pack, paks_of, sections};

static SLOTS: &str = include_str!("data/sound_slots.json");
/// safe characters only, then the top load order suffix; SoundsScreen.tsx soundStem matches installed mods by the same rule
fn mod_stem(name: &str) -> String {
    let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-')).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}_9999999_P", if clean.is_empty() { "Custom sounds" } else { &clean })
}

#[derive(serde::Deserialize)]
struct Slot {
    id: String,
    banks: Vec<String>,
    sounds: Vec<u32>,
    #[serde(default)]
    silence: Vec<u32>,
    // Some skins play the same cue through their own bank and Sound objects.
    #[serde(default)]
    skin_banks: BTreeMap<String, Vec<u32>>,
}

fn slots() -> Vec<Slot> {
    #[derive(serde::Deserialize)]
    struct File { slots: Vec<Slot> }
    serde_json::from_str::<File>(SLOTS).map(|f| f.slots).unwrap_or_default()
}

fn dir() -> PathBuf { crate::app_dir().join("sounds") }

/// The slot's saved WAV, only for an id from the table (never a path someone typed).
fn wav_of(slot: &str) -> Result<PathBuf, String> {
    slots().iter().any(|s| s.id == slot).then(|| wav_in(&dir(), slot)).ok_or_else(|| "Not a sound slot".to_string())
}

fn wav_in(dir: &Path, slot: &str) -> PathBuf { dir.join(format!("{slot}.wav")) }

/// Held around every read and change of the saved sounds and their list: the commands run side by side.
fn one() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// an unreadable list is an error, never empty, or the next save would overwrite it; an unparsable one keeps every slot's WAV and loses only names
fn names(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    Ok(read_list(dir, "names.json")?.map_or_else(BTreeMap::new, |b| serde_json::from_slice(&b).unwrap_or_else(|_| {
        slots().into_iter().filter(|s| wav_in(dir, &s.id).is_file()).map(|s| (s.id, "Your sound".into())).collect()
    })))
}

/// Which part of a slot's WAV plays (seconds) and how much louder. The WAV itself stays the whole upload.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Edit { start: f64, end: f64, db: f64 }

impl Edit {
    fn checked(self) -> Result<Self, String> {
        let ok = (0.0..=31.0).contains(&self.start) && self.end > self.start && self.end <= 31.0 && (-24.0..=12.0).contains(&self.db);
        ok.then_some(self).ok_or_else(|| "Not a trim or volume this sound can have".into())
    }
}

fn edits(dir: &Path) -> Result<BTreeMap<String, Edit>, String> {
    read_edits(dir, false)
}

fn read_edits(dir: &Path, recover: bool) -> Result<BTreeMap<String, Edit>, String> {
    let Some(bytes) = read_list(dir, "edits.json")? else { return Ok(BTreeMap::new()) };
    if let Ok(saved) = serde_json::from_slice::<BTreeMap<String, Edit>>(&bytes) {
        if saved.values().all(|edit| edit.checked().is_ok()) { return Ok(saved); }
    }
    if !recover { return Err("The saved trims and volumes in edits.json are damaged.".into()); }
    // Only an explicit recovery can replace this list. Keep the exact bytes even for a truncated file.
    use std::io::Write;
    let mut copy = tempfile::Builder::new().prefix("edits-damaged-").suffix(".json").tempfile_in(dir).map_err(|e| e.to_string())?;
    copy.write_all(&bytes).and_then(|()| copy.as_file().sync_all()).map_err(|e| e.to_string())?;
    copy.keep().map_err(|e| e.to_string())?;
    let saved = serde_json::from_slice::<BTreeMap<String, &serde_json::value::RawValue>>(&bytes).unwrap_or_default()
        .into_iter().filter_map(|(slot, value)| Some((slot, serde_json::from_str::<Edit>(value.get()).ok()?.checked().ok()?))).collect();
    save_list(dir, "edits.json", &saved)?;
    Ok(saved)
}

fn read_list(dir: &Path, file: &str) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(dir.join(file)) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("The list of your sounds could not be read: {e}")),
    }
}

fn save_list<T: serde::Serialize>(dir: &Path, file: &str, list: &BTreeMap<String, T>) -> Result<(), String> {
    // written beside it, then swapped in: cut short, the last list stays
    let part = dir.join(format!("{file}.part"));
    std::fs::write(&part, serde_json::to_vec(list).unwrap()).and_then(|_| std::fs::rename(&part, dir.join(file)))
        .map_err(|e| { let _ = std::fs::remove_file(&part); format!("The list of your sounds could not be saved: {e}") })
}

fn save_names(dir: &Path, names: &BTreeMap<String, String>) -> Result<(), String> { save_list(dir, "names.json", names) }

/// Changes one slot in both lists. When `last` fails, both go back to what they were.
fn relist(dir: &Path, slot: &str, name: Option<String>, edit: Option<Edit>, last: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let (was, had) = (names(dir)?, edits(dir)?);
    let (mut n, mut e) = (was.clone(), had.clone());
    match name { Some(name) => n.insert(slot.into(), name), None => n.remove(slot) };
    match edit { Some(edit) => e.insert(slot.into(), edit), None => e.remove(slot) };
    save_names(dir, &n)?;
    let edits_changed = e != had;
    let done = if edits_changed { save_list(dir, "edits.json", &e) } else { Ok(()) }.and_then(|_| last());
    if done.is_err() {
        let _ = save_names(dir, &was);
        if edits_changed { let _ = save_list(dir, "edits.json", &had); }
    }
    done
}

/// The slots that have a sound, as the screen shows them and Make mod builds them: a name in the list and its WAV.
fn filled(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let (mut n, known) = (names(dir)?, slots());
    n.retain(|slot, _| known.iter().any(|s| s.id == *slot) && wav_in(dir, slot).is_file());
    Ok(n)
}

fn put(dir: &Path, slot: &str, name: String, wav: &[u8], edit: Option<Edit>) -> Result<(), String> {
    let _one = one();
    let path = wav_in(dir, slot);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // written beside it, then swapped in, the lists before the WAV: whatever fails, the slot keeps its last sound, name, and edit
    let part = path.with_extension("part");
    std::fs::write(&part, wav).map_err(|e| e.to_string())
        .and_then(|_| relist(dir, slot, Some(name), edit, || std::fs::rename(&part, &path).map_err(|e| e.to_string())))
        .inspect_err(|_| { let _ = std::fs::remove_file(&part); })
}

fn clear(dir: &Path, slot: &str) -> Result<(), String> {
    let _one = one();
    let path = wav_in(dir, slot);
    // the lists before the WAV goes, and back when it cannot: "not cleared" leaves the slot as it was
    relist(dir, slot, None, None, || match std::fs::remove_file(&path) {
        Err(e) if path.exists() => Err(format!("Its sound could not be removed: {e}")),
        _ => Ok(()),
    })
}

fn set_edit(dir: &Path, slot: &str, edit: Option<Edit>) -> Result<(), String> {
    let _one = one();
    if !filled(dir)?.contains_key(slot) { return Err("This slot has no sound.".into()) }
    let mut e = edits(dir)?;
    match edit { Some(edit) => e.insert(slot.into(), edit.checked()?), None => e.remove(slot) };
    save_list(dir, "edits.json", &e)
}

/// What Make mod builds, in the table's order.
fn chosen(dir: &Path) -> Result<Vec<(Slot, Vec<u8>, Option<Edit>)>, String> {
    let _one = one();
    let (filled, edits) = (filled(dir)?, edits(dir)?);
    slots().into_iter().filter_map(|s| Some((filled.get(&s.id)?, s))).map(|(name, s)| {
        let edit = edits.get(&s.id).copied();
        std::fs::read(wav_in(dir, &s.id)).map(|wav| (s, wav, edit)).map_err(|e| format!("Your sound {name} could not be read: {e}"))
    }).collect()
}

/// The part of a sound its edit keeps, at its volume. Heard in the app and built into the mod by the same code.
#[allow(clippy::cast_possible_truncation)] // read_wav caps a sound at 31 seconds and Edit::checked its times and volume
fn render(pcm: &[i16], rate: u32, ch: u16, edit: &Edit) -> Vec<i16> {
    const CEILING: f32 = 0.89; // -1 dBFS, room for what compression adds to a peak
    let (ch, hz) = (ch as usize, rate as f64);
    let frames = pcm.len() / ch;
    let least = ((hz * 0.02) as usize).clamp(1, frames);
    let from = ((edit.start * hz).round() as usize).min(frames - least);
    let to = ((edit.end * hz).round() as usize).clamp(from + least, frames);
    let kept = &pcm[from * ch..to * ch];
    let n = to - from;
    // a cut in the middle of a wave clicks, so a cut end fades over 5 ms
    let fade = ((hz * 0.005) as usize).clamp(1, n.div_ceil(2));
    let mut gain: Vec<f32> = (0..n).map(|i| {
        let a = if from > 0 { i as f32 / fade as f32 } else { 1.0 };
        let b = if to < frames { (n - 1 - i) as f32 / fade as f32 } else { 1.0 };
        a.min(b).min(1.0)
    }).collect();
    let volume = 10f32.powf(edit.db as f32 / 20.0);
    let level = |i: usize| kept[i * ch..(i + 1) * ch].iter().fold(0f32, |m, s| m.max((*s as f32 / 32768.0).abs()));
    // a file already louder than the ceiling keeps its own peaks: turning it up never turns them down
    let ceiling = (0..n).map(level).fold(CEILING, f32::max);
    if volume > 1.0 {
        let ahead = (hz * 0.003) as usize;
        let mut hold = vec![1f32; n];
        for i in 0..n {
            let peak = level(i) * volume;
            if peak <= ceiling { continue }
            let need = ceiling / peak;
            for back in 0..=ahead.min(i) { // the gain slides down over the 3 ms before a peak
                let h = &mut hold[i - back];
                *h = h.min(need + (1.0 - need) * back as f32 / (ahead + 1) as f32);
            }
        }
        let release = (-1.0 / (rate as f32 * 0.06)).exp();
        let mut now = 1f32;
        for (g, h) in gain.iter_mut().zip(hold) {
            now = h.min(1.0 + (now - 1.0) * release);
            *g *= now;
        }
    }
    kept.iter().enumerate().map(|(i, s)| (*s as f32 * volume * gain[i / ch]).round() as i16).collect()
}

/// Loudness in LUFS (ITU-R BS.1770-4: K-weighted, 400 ms blocks a quarter apart, both gates). None for silence. A sound under 400 ms is one block.
#[allow(clippy::cast_possible_truncation)] // a sound is at most a few million samples
fn loudness(pcm: &[i16], rate: u32, ch: u16) -> Option<f64> {
    let (ch, fs) = (ch as usize, rate as f64);
    // the standard's two filters, worked out for this rate: a high shelf, then a high pass
    let shelf = {
        let (k, q) = ((std::f64::consts::PI * 1681.974450955533 / fs).tan(), 0.7071752369554196);
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]
    };
    let pass = {
        let (k, q) = ((std::f64::consts::PI * 38.13547087602444 / fs).tan(), 0.5003270373238773);
        let a0 = 1.0 + k / q + k * k;
        [1.0, -2.0, 1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]
    };
    let frames = pcm.len() / ch;
    let mut power = vec![0f64; frames]; // all channels together
    for c in 0..ch {
        let mut held = [[0f64; 2]; 2];
        for (i, p) in power.iter_mut().enumerate() {
            let mut x = pcm[i * ch + c] as f64 / 32768.0;
            for ([b0, b1, b2, a1, a2], z) in [shelf, pass].into_iter().zip(&mut held) {
                let y = b0 * x + z[0];
                *z = [b1 * x - a1 * y + z[1], b2 * x - a2 * y];
                x = y;
            }
            *p += x * x;
        }
    }
    let block = ((fs * 0.4) as usize).clamp(1, frames.max(1));
    let blocks: Vec<f64> = power.windows(block).step_by((block / 4).max(1)).map(|w| w.iter().sum::<f64>() / block as f64).collect();
    let lufs = |p: f64| -0.691 + 10.0 * p.log10();
    let mean = |over: f64| {
        let kept: Vec<f64> = blocks.iter().copied().filter(|p| lufs(*p) > over).collect();
        (!kept.is_empty()).then(|| lufs(kept.iter().sum::<f64>() / kept.len() as f64))
    };
    mean(-70.0).and_then(|all| mean((all - 10.0).max(-70.0)))
}

#[derive(serde::Serialize, Debug, PartialEq)]
pub struct Match {
    db: f64,
    /// its volume cannot go far enough to sound as loud as the original
    short: bool,
}

/// The volume, in the slider's half dB steps, that makes the kept part as loud as `target`. None for silence.
fn match_volume(target: f64, pcm: &[i16], rate: u32, ch: u16, edit: Edit) -> Option<Match> {
    let at = |db: f64| loudness(&render(pcm, rate, ch, &Edit { db, ..edit }), rate, ch);
    // turned up, the limiter holds the peaks back, so what came out is measured again
    let mut db = 0f64;
    for _ in 0..4 {
        db = (db + target - at(db)?).clamp(-24.0, 12.0);
    }
    let db = (db * 2.0).round() / 2.0;
    Some(Match { db, short: (target - at(db)?).abs() > 1.0 })
}

#[allow(clippy::cast_possible_truncation)] // read_wav caps a sound at 31 seconds
fn write_wav(pcm: &[i16], rate: u32, ch: u16) -> Vec<u8> {
    let size = pcm.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    for v in [1, ch] { out.extend_from_slice(&v.to_le_bytes()) }
    for v in [rate, rate * ch as u32 * 2] { out.extend_from_slice(&v.to_le_bytes()) }
    for v in [ch * 2, 16] { out.extend_from_slice(&v.to_le_bytes()) }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for s in pcm { out.extend_from_slice(&s.to_le_bytes()) }
    out
}

/// A Sound object in a bank's HIRC: where its body starts (plugin u32, stream type u8, source id u32, size u32).
struct SoundObj { body: usize, stream: u8, source: u32 }

/// Every Sound object (HIRC type 2) of a bank, by id, with offsets into the whole bank.
fn sound_objects(b: &[u8]) -> Result<HashMap<u32, SoundObj>, String> {
    let hirc = sections(b)?.into_iter().find(|(t, _)| t == b"HIRC").map(|(_, r)| r).ok_or("the bank has no HIRC")?;
    let u32_at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).ok_or("HIRC runs short");
    let count = u32_at(hirc.start)?;
    let (mut out, mut p) = (HashMap::new(), hirc.start + 4);
    for _ in 0..count {
        let (t, size, id) = (*b.get(p).ok_or("HIRC runs short")?, u32_at(p + 1)? as usize, u32_at(p + 5)?);
        if t == 2 && size >= 17 {
            out.insert(id, SoundObj { body: p + 9, stream: *b.get(p + 13).ok_or("HIRC runs short")?, source: u32_at(p + 14)? });
        }
        p += 5 + size;
    }
    if p != hirc.end { return Err("the HIRC walk did not end on the section end".into()) }
    Ok(out)
}

/// returns the bank and the streamed files to write beside it (media id, bytes)
/// slots go in place of their files, even shared ones; for a file listed twice the first entry wins, so real sounds come before silences
/// `room`: the most bytes the bank may have
fn put_sounds(room: u64, game: &[u8], slots: &[(&[u32], &[u8])]) -> Result<(Vec<u8>, Vec<(u32, Vec<u8>)>), String> {
    let objs = sound_objects(game)?;
    let mut pick: BTreeMap<u32, &[u8]> = media(game)?.into_iter().collect();
    let (mut replaced, mut streamed) = (BTreeSet::new(), vec![]);
    for (sounds, wem) in slots {
        for sid in *sounds {
            let o = objs.get(sid).ok_or("The game changed these sounds. repakxtra needs an update for them.")?;
            if !pick.contains_key(&o.source) { return Err("The game changed these sounds. repakxtra needs an update for them.".into()) }
            if replaced.insert(o.source) { pick.insert(o.source, wem); }
            if o.stream != 0 && !streamed.iter().any(|(m, _): &(u32, Vec<u8>)| *m == o.source) { streamed.push((o.source, pick[&o.source].to_vec())) }
        }
    }
    Ok((bank_with(room, game, &pick, None)?, streamed))
}

#[derive(serde::Serialize)]
pub struct SoundsState {
    /// slot id -> the name of the file it was made from
    names: BTreeMap<String, String>,
    edits: BTreeMap<String, Edit>,
    /// slot id -> how long its whole sound is
    seconds: BTreeMap<String, f32>,
    /// Play original needs the preview kit's decoder
    can_play_original: bool,
}

/// One slot's name and edit, as sounds_state tells them for every slot.
fn saved_in(dir: &Path, slot: &str) -> Result<Option<(String, Option<Edit>)>, String> {
    let (mut names, mut edits) = (names(dir)?, edits(dir)?);
    Ok(names.remove(slot).filter(|_| wav_in(dir, slot).is_file()).map(|name| (name, edits.remove(slot))))
}

/// A saved WAV's length from its header and size, without reading its samples. The page writes the plain 44-byte header.
fn wav_seconds(path: &Path) -> Option<f32> {
    let (mut head, mut file) = ([0u8; 44], std::fs::File::open(path).ok()?);
    std::io::Read::read_exact(&mut file, &mut head).ok()?;
    seconds_of(&head, file.metadata().ok()?.len())
}

fn seconds_of(head: &[u8], len: u64) -> Option<f32> {
    if head.get(12..16)? != b"fmt " || head.get(36..40)? != b"data" { return None }
    let rate = u32::from_le_bytes(head[28..32].try_into().ok()?);
    (len >= 44 && rate > 0).then(|| (len - 44) as f32 / rate as f32)
}

/// The folder a streamed file sits in under Media: its id's first two digits.
fn first2(id: u32) -> String { id.to_string().chars().take(2).collect() }

/// Where a bank's streamed files sit, as sound keys: wwiseaudio/media/ or wwiseaudio/media/english(us)/.
fn media_dir(bank_key: &str) -> String {
    let lang = bank_key.rsplit_once('/').map(|(d, _)| d.trim_start_matches("wwiseaudio").trim_start_matches('/')).unwrap_or("");
    if lang.is_empty() { "wwiseaudio/media/".into() } else { format!("wwiseaudio/media/{lang}/") }
}

pub(crate) fn vgmstream() -> PathBuf {
    crate::xtra_previews::generator(false).unwrap_or_else(crate::xtra_kit::kit_dir).join("vgmstream/vgmstream-cli.exe")
}

#[tauri::command(async)]
pub fn sounds_state(recover: Option<bool>) -> Result<SoundsState, String> {
    let _one = one();
    let (names, mut edits) = (filled(&dir())?, read_edits(&dir(), recover.unwrap_or(false))?);
    edits.retain(|slot, _| names.contains_key(slot));
    let seconds = names.keys().filter_map(|slot| Some((slot.clone(), wav_seconds(&wav_in(&dir(), slot))?))).collect();
    Ok(SoundsState { names, edits, seconds, can_play_original: vgmstream().is_file() })
}

/// What a slot holds before a save takes its place, without reading every other sound.
#[tauri::command(async)]
pub fn sounds_saved(slot: String) -> Result<Option<(String, Option<Edit>)>, String> {
    wav_of(&slot)?;
    let _one = one();
    saved_in(&dir(), &slot)
}

/// saves a slot's sound from a raw 48 kHz 16-bit WAV body; slot, name, and the edit an Undo brings back come as headers. Returns its seconds as sounds_state tells them
#[tauri::command(async)]
pub fn sounds_set(request: tauri::ipc::Request<'_>) -> Result<Option<f32>, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("Not a sound".into()) };
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).and_then(|v| urlencoding::decode(v).ok()).map(|v| v.into_owned()).unwrap_or_default();
    let (slot, name) = (header("slot"), header("name"));
    wav_of(&slot)?;
    read_wav(bytes)?; // only a WAV the encoder can take is kept
    let edit = match header("edit") { e if e.is_empty() => None, e => Some(serde_json::from_str::<Edit>(&e).map_err(|e| e.to_string())?.checked()?) };
    put(&dir(), &slot, name.chars().take(200).collect(), bytes, edit)?;
    Ok(seconds_of(bytes, bytes.len() as u64))
}

#[tauri::command(async)]
pub fn sounds_clear(slot: String) -> Result<(), String> {
    wav_of(&slot)?;
    clear(&dir(), &slot)
}

/// Trims a slot's sound and sets its volume, or with no edit goes back to the whole upload.
#[tauri::command(async)]
pub fn sounds_edit(slot: String, edit: Option<Edit>) -> Result<(), String> {
    wav_of(&slot)?;
    set_edit(&dir(), &slot, edit)
}

fn saved_wav(slot: &str) -> Result<Vec<u8>, String> {
    std::fs::read(wav_of(slot)?).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "This slot has no sound.".to_string(),
        _ => format!("Could not read the saved sound: {e}"),
    })
}

/// A slot's sound as the mod will have it, to play it.
#[tauri::command(async)]
pub fn sounds_get(slot: String) -> Result<tauri::ipc::Response, String> {
    let _one = one();
    let wav = saved_wav(&slot)?;
    let Some(edit) = edits(&dir())?.remove(&slot) else { return Ok(tauri::ipc::Response::new(wav)) };
    let (pcm, rate, ch) = read_wav(&wav)?;
    Ok(tauri::ipc::Response::new(write_wav(&render(&pcm, rate, ch, &edit), rate, ch)))
}

/// A slot's whole upload, for its waveform and for Undo.
#[tauri::command(async)]
pub fn sounds_source(slot: String) -> Result<tauri::ipc::Response, String> {
    let _one = one();
    saved_wav(&slot).map(tauri::ipc::Response::new)
}

/// A dropped or browsed audio file's bytes, for the page to decode. Only audio files, at most 64 MB.
#[tauri::command(async)]
pub fn sounds_read(path: String) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    let ok = p.extension().and_then(|x| x.to_str()).is_some_and(|x| ["wav", "mp3", "ogg", "flac", "m4a"].contains(&x.to_lowercase().as_str()));
    if !ok { return Err("Not a sound file. Use a .wav, .mp3, or .ogg.".into()) }
    if std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) > 64 << 20 { return Err("That file is over 64 MB.".into()) }
    std::fs::read(&p).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
}

/// The audio files directly inside a dropped folder, for matching to slots by name.
#[tauri::command(async)]
pub fn sounds_folder(path: String) -> Vec<String> {
    let audio = ["wav", "mp3", "ogg", "flac", "m4a"];
    std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()).is_some_and(|x| audio.contains(&x.to_lowercase().as_str())))
        .map(|p| p.to_string_lossy().to_string()).collect()
}

/// The game's own version of a slot (its first Sound object), as WAV, through the preview kit.
#[tauri::command]
pub async fn sounds_original(slot: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<tauri::ipc::Response, String> {
    let paks = paks_of(&state).ok_or("The game folder is not set.")?;
    crate::blocking(move || original_wav(&slot, &paks).map(tauri::ipc::Response::new)).await
}

/// The volume that makes a slot's kept part as loud as the game's own sound.
#[tauri::command]
pub async fn sounds_match(slot: String, edit: Edit, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Match, String> {
    let (paks, edit) = (paks_of(&state).ok_or("The game folder is not set.")?, edit.checked()?);
    crate::blocking(move || {
        let upload = { let _one = one(); saved_wav(&slot)? };
        let (game, rate, ch) = read_wav(&original_wav(&slot, &paks)?)?;
        let target = loudness(&game, rate, ch).ok_or("The in-game sound is silent, so there is nothing to match.")?;
        let (pcm, rate, ch) = read_wav(&upload)?;
        let to = match_volume(target, &pcm, rate, ch, edit).ok_or("The part you kept is silent.")?;
        let _one = one();
        if saved_wav(&slot)? != upload { return Err("The upload changed. Try again.".into()); }
        Ok(to)
    }).await
}

fn original_wav(slot: &str, paks: &Path) -> Result<Vec<u8>, String> {
    let exe = vgmstream();
    if !exe.is_file() { return Err("The sound decoder is missing. Reinstall the app.".to_string()) }
    let s = slots().into_iter().find(|s| s.id == slot).ok_or("Not a sound slot")?;
    let files = game_files(paks);
    let (pak, entry) = files.get(&s.banks[0]).ok_or("The game's sound bank was not found.")?;
    let bank = extract(pak, entry).ok_or("The game's sound bank could not be read.")?;
    let objs = sound_objects(&bank)?;
    let src = objs.get(&s.sounds[0]).ok_or("The game changed this sound.")?.source;
    // a streamed sound's bank copy is only its start: the whole file sits in Media
    let loose = format!("{}{}/{src}.wem", media_dir(&s.banks[0]), first2(src));
    let wem = files.get(&loose).and_then(|(p, e)| extract(p, e)).map(|b| b.to_vec())
        .or_else(|| media(&bank).ok()?.into_iter().find(|(m, _)| *m == src).map(|(_, d)| d.to_vec()))
        .ok_or("The game's sound could not be found.")?;
    decode_wem(&exe, wem)
}

/// 16-bit PCM WAV -> (samples, rate, channels).
fn read_wav(b: &[u8]) -> Result<(Vec<i16>, u32, u16), String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" { return Err("Not a WAV".into()) }
    let (mut p, mut fmt, mut data) = (12usize, None, None);
    while p + 8 <= b.len() {
        let size = u32::from_le_bytes(b[p + 4..p + 8].try_into().unwrap()) as usize;
        let body = &b[p + 8..(p + 8 + size).min(b.len())];
        match &b[p..p + 4] { b"fmt " if body.len() >= 16 => fmt = Some(body), b"data" => data = Some(body), _ => {} }
        p += 8 + size + (size & 1);
    }
    let (fmt, data) = (fmt.ok_or("WAV without fmt")?, data.ok_or("WAV without data")?);
    let (tag, ch, rate, bits) = (u16::from_le_bytes([fmt[0], fmt[1]]), u16::from_le_bytes([fmt[2], fmt[3]]), u32::from_le_bytes(fmt[4..8].try_into().unwrap()), u16::from_le_bytes([fmt[14], fmt[15]]));
    if tag != 1 || bits != 16 || !(ch == 1 || ch == 2) || !(8000..=192000).contains(&rate) { return Err("Not a 16-bit mono or stereo PCM WAV".into()) }
    let pcm: Vec<i16> = data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    if pcm.len() < ch as usize { return Err("The sound is empty".into()) }
    if pcm.len() / ch as usize > rate as usize * 31 { return Err("The sound is over 30 seconds".into()) } // the page cuts at 30
    Ok((pcm, rate, ch))
}

// A partial Library listing cannot establish that a sound name is free.
fn installed_paths(mods: &Path) -> Result<Vec<PathBuf>, String> {
    if !mods.is_dir() {
        return Err("The mods folder is unavailable.".into());
    }
    let mut paths = Vec::new();
    for entry in walkdir::WalkDir::new(mods).into_iter().filter_entry(crate::xtra_bundle::library_walk) {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().is_dir() && crate::xtra_bundle::is_main(entry.path()) && !crate::xtra_builtins::is_own(entry.path()) {
            paths.push(entry.into_path());
        }
    }
    Ok(paths)
}

#[tauri::command]
pub async fn sounds_installed(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<PathBuf>, String> {
    let mods = state.lock().unwrap().game_path.clone();
    let changed = "The Library is changing. Try again when it finishes.";
    let era = crate::xtra_mutation::era().ok_or(changed)?;
    let paths = installed_paths(&mods)?;
    if crate::xtra_mutation::era() != Some(era) || state.lock().unwrap().game_path != mods {
        return Err(changed.into());
    }
    Ok(paths)
}

/// Makes a mod from every slot with a sound, for the install card. Returns its path.
#[tauri::command]
pub async fn sounds_make(state: State<'_, Arc<Mutex<crate::AppState>>>, name: Option<String>) -> Result<String, String> {
    let paks = paks_of(&state).ok_or("The game folder is not set.")?;
    let stem = mod_stem(name.as_deref().unwrap_or(""));
    tauri::async_runtime::spawn_blocking(move || make(&dir(), paks, &stem)).await.map_err(|e| e.to_string())?
}

fn bank_picks<'a>(slots: impl Iterator<Item = &'a Slot> + Clone, wems: &'a [Vec<u8>], quiet: &'a [u8]) -> BTreeMap<&'a str, Vec<(&'a [u32], &'a [u8])>> {
    let mut by_bank: BTreeMap<&str, Vec<(&[u32], &[u8])>> = BTreeMap::new();
    for (s, wem) in slots.clone().zip(wems) {
        for b in &s.banks { by_bank.entry(b).or_default().push((&s.sounds, wem)) }
        for (b, ids) in &s.skin_banks { by_bank.entry(b).or_default().push((ids, wem)) }
    }
    // Real sounds precede silence because put_sounds keeps the first replacement for each file.
    for s in slots.filter(|s| !s.silence.is_empty()) {
        for b in &s.banks { by_bank.entry(b).or_default().push((&s.silence, quiet)) }
    }
    by_bank
}

/// The build behind Make mod, from a folder of saved sounds and the game's Paks folder.
fn make(dir: &Path, paks: PathBuf, stem: &str) -> Result<String, String> {
    {
        // one build at a time (a page reload mid-build could start a second over the same files)
        static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) { return Err("The sounds mod is already being made.".to_string()) }
        struct Done;
        impl Drop for Done { fn drop(&mut self) { BUSY.store(false, std::sync::atomic::Ordering::SeqCst) } }
        let _done = Done;
        let chosen = chosen(dir)?;
        if chosen.is_empty() { return Err("Add a sound to a slot first.".into()) }
        // encode each once, in parallel (a few seconds of audio each)
        use rayon::prelude::*;
        let wems: Vec<Result<Vec<u8>, String>> = chosen.par_iter().map(|(s, wav, edit)| {
            let (mut pcm, rate, ch) = read_wav(wav)?;
            if let Some(edit) = edit { pcm = render(&pcm, rate, ch, edit) }
            crate::xtra_wem::encode(&pcm, rate, ch).map_err(|e| format!("{}: {e}", s.id))
        }).collect();
        let wems = wems.into_iter().collect::<Result<Vec<_>, _>>()?;
        let files = game_files(&paks);
        let quiet = crate::xtra_wem::silence();
        let by_bank = bank_picks(chosen.iter().map(|(s, ..)| s), &wems, &quiet);
        let mut entries = vec![];
        for (key, slots) in by_bank {
            let Some((pak, entry)) = files.get(key) else {
                if media_dir(key) != "wwiseaudio/media/" { continue } // a voice language this install lacks
                return Err("The game's sound bank was not found. Check the mods folder in Settings > General.".into());
            };
            let game = extract(pak, entry).ok_or_else(|| format!("{key} could not be read"))?;
            let media_dir = media_dir(key);
            let lang = media_dir != "wwiseaudio/media/";
            let (bank, streamed) = put_sounds(MOST_HELD, &game, &slots).map_err(|e| format!("{key}: {e}"))?;
            // the entry's own case for the folders: Marvel/Content/WwiseAudio/English(US)/bnk_vo_system.bnk
            let real_lang = entry.replace('\\', "/").rsplit('/').nth(1).filter(|_| lang).map(str::to_string);
            let bank_file = match &real_lang { Some(l) => format!("Marvel/Content/WwiseAudio/{l}/{}", key.rsplit('/').next().unwrap()), None => format!("Marvel/Content/WwiseAudio/{}", key.rsplit('/').next().unwrap()) };
            entries.push((bank_file, bank));
            for (id, wem) in streamed {
                let first2 = first2(id);
                let file = match &real_lang { Some(l) => format!("Marvel/Content/WwiseAudio/Media/{l}/{first2}/{id}.wem"), None => format!("Marvel/Content/WwiseAudio/Media/{first2}/{id}.wem") };
                entries.push((file, wem));
            }
        }
        if entries.is_empty() { return Err("The game's sound banks were not found.".into()) }
        // a fresh folder each time: the install card copies the pak into ~mods, this one is only handed over
        let out = dir.join("out");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let dest = out.join(format!("{stem}.pak"));
        pack(&dest, &entries).map_err(|e| format!("Could not pack the sounds: {e}"))?;
        Ok(dest.to_string_lossy().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_measures_the_trim_before_volume_and_gates_silence() {
        let tone = |a: i16| (0..48000).map(|i| if i % 48 < 24 { a } else { -a }).collect::<Vec<_>>();
        let mut own = tone(10000);
        own.extend(tone(1200));
        let edit = Edit { start: 1.0, end: 2.0, db: -8.0 };
        let gain = |a| loudness(&tone(a), 48000, 1).and_then(|target| match_volume(target, &own, 48000, 1, edit));
        assert_eq!(gain(2400), Some(Match { db: 6.0, short: false }));
        assert_eq!(gain(24000), Some(Match { db: 12.0, short: true }));
        assert_eq!(gain(30), Some(Match { db: -24.0, short: true }));
        assert_eq!(gain(0), None);
        let mono = tone(1200);
        let stereo: Vec<_> = mono.iter().flat_map(|&s| [s, s]).collect();
        assert!((loudness(&stereo, 48000, 2).unwrap() - loudness(&mono, 48000, 1).unwrap() - 3.01).abs() < 0.01);
        assert!(loudness(&mono[..4800], 48000, 1).is_some());
    }

    #[test]
    fn sound_names_include_disabled_and_nested_mods_and_require_a_readable_folder() {
        let d = tempfile::tempdir().unwrap();
        let nested = d.path().join("Nested");
        assert!(installed_paths(&nested).is_err());
        std::fs::create_dir(&nested).unwrap();
        let off = nested.join("Sound Mod 1.pak.bak_repak");
        std::fs::write(&off, b"mod").unwrap();
        std::fs::write(nested.join("Sound Mod 1.utoc"), b"toc").unwrap();
        let stage = d.path().join(".repakxtra-installing");
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("Sound Mod 2.pak"), b"unfinished").unwrap();
        assert_eq!(installed_paths(d.path()).unwrap(), vec![off]);
    }

    #[test]
    fn a_saved_sound_tells_its_length_from_its_header() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.wav");
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&192000u32.to_le_bytes());
        wav.extend_from_slice(b"\x04\0\x10\0data\0\0\0\0");
        wav.resize(44 + 96000, 0);
        std::fs::write(&path, &wav).unwrap();
        assert_eq!(wav_seconds(&path), Some(0.5));
        assert_eq!(seconds_of(&wav, wav.len() as u64), wav_seconds(&path), "a save answers what the next state read finds");
        assert_eq!(seconds_of(&wav[..20], 20), None);
        std::fs::write(&path, &wav[..20]).unwrap();
        assert_eq!(wav_seconds(&path), None);
    }

    /// A bank with one HIRC of Sound objects and media, the shape put_sounds reads.
    fn bank(sounds: &[(u32, u8, u32)], media: &[(u32, &[u8])]) -> Vec<u8> {
        let mut hirc = (sounds.len() as u32).to_le_bytes().to_vec();
        for (id, stream, src) in sounds {
            let mut body = id.to_le_bytes().to_vec();
            body.extend_from_slice(&0x40001u32.to_le_bytes());
            body.push(*stream);
            body.extend_from_slice(&src.to_le_bytes());
            body.extend_from_slice(&[0; 8]);
            hirc.push(2);
            hirc.extend_from_slice(&(body.len() as u32).to_le_bytes());
            hirc.extend_from_slice(&body);
        }
        let (mut didx, mut data) = (vec![], vec![]);
        for (id, d) in media {
            didx.extend_from_slice(&id.to_le_bytes());
            didx.extend_from_slice(&(data.len() as u32).to_le_bytes());
            didx.extend_from_slice(&(d.len() as u32).to_le_bytes());
            data.extend_from_slice(d);
            data.resize(data.len().div_ceil(16) * 16, 0);
        }
        let mut b = vec![];
        for (t, body) in [(b"BKHD", vec![0u8; 8]), (b"DIDX", didx), (b"DATA", data), (b"HIRC", hirc)] {
            b.extend_from_slice(t);
            b.extend_from_slice(&(body.len() as u32).to_le_bytes());
            b.extend_from_slice(&body);
        }
        b
    }

    #[test]
    fn every_file_is_replaced_in_place_and_the_first_replacement_wins() {
        // Sounds 10 and 11 share file 100 (First KO and Double kill), Sound 12 alone plays 200 (streamed)
        let game = bank(&[(10, 0, 100), (11, 0, 100), (12, 1, 200)], &[(100, b"aaaa"), (200, b"bbbb")]);
        let silence: &[u8] = b"QUIET";
        let (out, streamed) = put_sounds(MOST_HELD, &game, &[(&[10], b"NEW1"), (&[12], b"NEW2"), (&[11], silence)]).unwrap();
        let objs = sound_objects(&out).unwrap();
        let m: BTreeMap<u32, Vec<u8>> = media(&out).unwrap().into_iter().map(|(i, d)| (i, d.to_vec())).collect();
        assert_eq!((objs[&10].source, objs[&11].source, objs[&12].source), (100, 100, 200), "no Sound object is pointed at a new file");
        assert_eq!(m[&100], b"NEW1", "the shared file holds the first entry's sound, a later silence does not replace it");
        assert_eq!(m[&200], b"NEW2");
        assert_eq!(m.len(), 2, "no file added");
        assert_eq!(streamed, vec![(200, b"NEW2".to_vec())], "a streamed sound also goes to Media");
        let hirc = |b: &[u8]| { let (_, r) = sections(b).unwrap().into_iter().find(|(t, _)| t == b"HIRC").unwrap(); b[r].to_vec() };
        assert_eq!(hirc(&out), hirc(&game), "the HIRC is the game's, byte for byte");
    }

    #[test]
    fn a_small_sound_file_that_unpacks_past_the_limit_is_not_built() {
        // ten numbers for the same bytes, as a damaged bank lists them
        let mut game = bank(&[(10, 0, 100)], &[(100, &[7; 1000])]);
        let one = sections(&game).unwrap().into_iter().find(|(t, _)| t == b"DIDX").unwrap().1;
        let entries: Vec<u8> = (100u32..110).flat_map(|id| [&id.to_le_bytes(), &game[one.start + 4..one.end]].concat()).collect();
        game.splice(one.start - 4..one.end, [&(entries.len() as u32).to_le_bytes()[..], &entries].concat());
        let put = |room: u64| put_sounds(room, &game, &[(&[10], b"NEW")]).map(|(b, _)| b.len() as u64);
        let whole = put(MOST_HELD).unwrap();
        assert!(whole > 9_000 && game.len() < 2_000);
        assert_eq!(put(whole), Ok(whole));
        assert!(put(whole - 1).is_err());
    }

    #[test]
    fn a_replacement_is_in_the_codec_its_sound_object_declares() {
        let tone: Vec<i16> = (0..4800).map(|i| ((i as f32 * 0.05).sin() * 12000.0) as i16).collect();
        for wem in [crate::xtra_wem::encode(&tone, 48000, 1).unwrap(), crate::xtra_wem::silence()] {
            let game = bank(&[(10, 0, 100)], &[(100, b"aaaa")]);
            let (out, _) = put_sounds(MOST_HELD, &game, &[(&[10], &wem)]).unwrap();
            let body = sound_objects(&out).unwrap()[&10].body;
            assert_eq!(out[body..body + 4], [1, 0, 4, 0], "the bank says Vorbis");
            let made = media(&out).unwrap().into_iter().find(|(id, _)| *id == 100).unwrap().1;
            assert_eq!(made[20..22], [0xFF, 0xFF], "the file has to be Vorbis too");
        }
    }

    /// run by hand: SOUNDS_BANKS is a folder holding Marvel/Content/WwiseAudio as extracted from the game, SOUNDS_OUT receives the rebuilt banks and streamed files
    /// Each slot gets a tone of its own pitch (440 Hz plus 20 Hz per place in the table), to check by decoding them
    #[test]
    #[ignore]
    fn real_banks() {
        let (Ok(src), Ok(out)) = (std::env::var("SOUNDS_BANKS"), std::env::var("SOUNDS_OUT")) else { return };
        let all = slots();
        let wems: Vec<Vec<u8>> = all.iter().enumerate().map(|(i, _)| {
            let f = 440.0 + 20.0 * i as f32;
            let pcm: Vec<i16> = (0..48000).map(|n| ((n as f32 * f * std::f32::consts::TAU / 48000.0).sin() * 12000.0) as i16).collect();
            crate::xtra_wem::encode(&pcm, 48000, 1).unwrap()
        }).collect();
        let quiet = crate::xtra_wem::silence();
        for (key, picks) in bank_picks(all.iter(), &wems, &quiet) {
            let rel = key.strip_prefix("wwiseaudio/").unwrap();
            let path = std::fs::read_dir(format!("{src}/Marvel/Content/WwiseAudio")).unwrap().flatten()
                .flat_map(|e| if e.path().is_dir() { std::fs::read_dir(e.path()).unwrap().flatten().map(|f| f.path()).collect() } else { vec![e.path()] })
                .find(|p| p.to_string_lossy().replace('\\', "/").to_lowercase().ends_with(rel)).unwrap();
            let game = std::fs::read(&path).unwrap();
            let (bank, streamed) = put_sounds(MOST_HELD, &game, &picks).unwrap();
            let dest = PathBuf::from(&out).join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::write(&dest, bank).unwrap();
            for (id, wem) in streamed { std::fs::write(dest.parent().unwrap().join(format!("stream_{id}.wem")), wem).unwrap() }
        }
    }

    #[test]
    fn mod_stem_keeps_safe_characters() {
        assert_eq!(mod_stem("  My  kill/sounds! v2 "), "My killsounds v2_9999999_P");
        assert_eq!(mod_stem("?!"), "Custom sounds_9999999_P");
    }

    fn ids(dir: &Path) -> (Vec<String>, Vec<String>) {
        let mut made: Vec<String> = chosen(dir).unwrap().into_iter().map(|(s, ..)| s.id).collect();
        made.sort();
        (filled(dir).unwrap().into_keys().collect(), made)
    }

    #[test]
    fn make_mod_builds_the_slots_the_screen_shows() {
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        put(dir, &all[0].id, "a.wav".into(), b"a", None).unwrap();
        put(dir, &all[1].id, "b.wav".into(), b"b", None).unwrap();
        // a save cut short between the WAV and its name, a WAV taken away, and a slot an update took out of the table
        std::fs::write(wav_in(dir, &all[2].id), b"c").unwrap();
        std::fs::remove_file(wav_in(dir, &all[1].id)).unwrap();
        put(dir, "a-slot-of-before", "d.wav".into(), b"d", None).unwrap();
        let (shown, made) = ids(dir);
        assert_eq!(shown, vec![all[0].id.clone()]);
        assert_eq!(made, shown);
        // a list cut short is still read: each slot with a WAV is shown and built, and the next save loses none
        std::fs::write(dir.join("names.json"), b"{\"comb").unwrap();
        let both: Vec<String> = [&all[0].id, &all[2].id].into_iter().cloned().collect::<BTreeSet<_>>().into_iter().collect();
        assert_eq!(ids(dir), (both.clone(), both));
        put(dir, &all[1].id, "b.wav".into(), b"b", None).unwrap();
        assert_eq!(filled(dir).unwrap().len(), 3);
        assert_eq!(names(dir).unwrap()[&all[0].id], "Your sound");
    }

    #[cfg(windows)]
    #[test]
    fn a_save_that_fails_keeps_the_last_sound_and_its_name() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        let cut = Edit { start: 0.1, end: 0.2, db: -3.0 };
        put(dir, &all[0].id, "old.wav".into(), b"old", Some(cut)).unwrap();
        // the list can be read but not replaced, then the WAV cannot
        for held in ["names.json".to_string(), "edits.json".to_string(), format!("{}.wav", all[0].id)] {
            let _held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join(&held)).unwrap();
            assert!(put(dir, &all[0].id, "new.wav".into(), b"new", None).is_err(), "{held}");
            assert!(clear(dir, &all[0].id).is_err(), "{held}");
            assert!(put(dir, &all[1].id, "other.wav".into(), b"other", None).is_err() || held != "names.json");
            assert_eq!((names(dir).unwrap()[&all[0].id].as_str(), std::fs::read(wav_in(dir, &all[0].id)).unwrap().as_slice()), ("old.wav", &b"old"[..]), "{held}");
            assert_eq!(edits(dir).unwrap()[&all[0].id], cut, "{held}");
            assert!(!wav_in(dir, &all[0].id).with_extension("part").exists() && !dir.join("names.json.part").exists(), "{held}: nothing is left beside them");
        }
    }

    #[test]
    fn an_edit_goes_with_its_sound_and_a_new_sound_starts_whole() {
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        let (id, cut) = (&all[0].id, Edit { start: 0.5, end: 1.0, db: 3.0 });
        assert!(set_edit(dir, id, Some(cut)).is_err(), "an empty slot has nothing to edit");
        put(dir, id, "a.wav".into(), b"a", None).unwrap();
        for bad in [Edit { end: 0.5, ..cut }, Edit { start: -1.0, ..cut }, Edit { db: 13.0, ..cut }, Edit { db: f64::NAN, ..cut }, Edit { end: f64::INFINITY, ..cut }] {
            assert!(set_edit(dir, id, Some(bad)).is_err(), "{bad:?}");
        }
        set_edit(dir, id, Some(cut)).unwrap();
        assert_eq!(chosen(dir).unwrap()[0].2, Some(cut), "Make mod builds the edit");
        put(dir, id, "b.wav".into(), b"b", None).unwrap();
        assert_eq!(edits(dir).unwrap().len(), 0, "another upload is never cut like the last one");
        put(dir, id, "a.wav".into(), b"a", Some(cut)).unwrap();
        assert_eq!(edits(dir).unwrap()[id], cut, "Undo brings the edit back");
        clear(dir, id).unwrap();
        assert_eq!(edits(dir).unwrap().len(), 0);
    }

    #[test]
    fn one_slot_is_told_the_same_as_all_of_them() {
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        let cut = Edit { start: 0.5, end: 1.0, db: 3.0 };
        for (s, edit) in [(&all[0], Some(cut)), (&all[1], None), (&all[2], Some(cut))] { put(dir, &s.id, format!("{}.wav", s.id), b"a", edit).unwrap() }
        std::fs::remove_file(wav_in(dir, &all[2].id)).unwrap();
        let same = |dir: &Path| {
            let (names, edits) = (filled(dir).unwrap(), edits(dir).unwrap());
            for s in &all[..4] { assert_eq!(saved_in(dir, &s.id).unwrap(), names.get(&s.id).map(|n| (n.clone(), edits.get(&s.id).copied())), "{}", s.id) }
            names.len()
        };
        assert_eq!(same(dir), 2, "a sound taken away is not told as saved");
        std::fs::write(dir.join("names.json"), b"{\"comb").unwrap();
        assert_eq!(same(dir), 2, "a list cut short is told the same way");
    }

    #[test]
    fn damaged_edits_are_never_replaced_or_built_as_whole_sounds() {
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        let id = &all[0].id;
        let cut = Edit { start: 0.5, end: 1.0, db: 3.0 };
        put(dir, id, "a.wav".into(), b"a", Some(cut)).unwrap();
        let file = dir.join("edits.json");
        for bad in ["{".into(), format!(r#"{{"{id}":{},"bad":{{"db":1e999}}}}"#, serde_json::to_string(&cut).unwrap()),
            serde_json::json!({id: cut, (&all[1].id): {"start": 0}}).to_string(),
            serde_json::json!({id: cut, (&all[1].id): Edit { db: 30.0, ..cut }}).to_string()] {
            std::fs::write(&file, &bad).unwrap();
            assert!(chosen(dir).is_err());
            assert!(set_edit(dir, id, None).is_err());
            assert!(put(dir, id, "b.wav".into(), b"b", None).is_err());
            assert!(clear(dir, id).is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
            assert_eq!(std::fs::read(wav_in(dir, id)).unwrap(), b"a");
            let kept = read_edits(dir, true).unwrap();
            assert_eq!(kept.get(id), (bad != "{").then_some(&cut));
            assert_eq!(edits(dir).unwrap(), kept);
            assert!(std::fs::read_dir(dir).unwrap().flatten().any(|entry| entry.file_name().to_string_lossy().starts_with("edits-damaged-")
                && std::fs::read_to_string(entry.path()).unwrap() == bad));
            assert_eq!(chosen(dir).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_cut_keeps_its_part_and_fades_only_the_cut_ends() {
        let flat = vec![10000i16; 48000 * 2]; // 1 s stereo
        let cut = |start, end| render(&flat, 48000, 2, &Edit { start, end, db: 0.0 });
        assert_eq!(cut(0.0, 1.0), flat, "nothing cut, nothing changed");
        let mid = cut(0.25, 0.75);
        assert_eq!((mid.len(), mid[0], mid[24000], mid[47999]), (48000, 0, 10000, 0));
        let tail = cut(0.5, 30.0);
        assert_eq!((tail.len(), tail[0], tail[47999]), (48000, 0, 10000), "the upload's own end is not faded, and a cut past it stops there");
        assert_eq!(cut(0.999, 1.0).len(), 960 * 2, "never shorter than 20 ms");
        assert_eq!(cut(5.0, 6.0).len(), 960 * 2);
        assert_eq!(render(&[7], 48000, 1, &Edit { start: 0.5, end: 0.6, db: 0.0 }).len(), 1);
        let (pcm, rate, ch) = read_wav(&write_wav(&mid, 48000, 2)).unwrap();
        assert_eq!((pcm, rate, ch), (mid, 48000, 2));
    }

    #[test]
    fn louder_never_clips_and_quiet_parts_get_the_whole_gain() {
        let at = |amp: f32| move |i: usize| ((i as f32 * 0.1).sin() * amp * 32767.0) as i16;
        let pcm: Vec<i16> = (0..24000).map(at(0.1)).chain((0..4800).map(at(0.8))).chain((0..24000).map(at(0.1))).collect();
        let peak = |p: &[i16]| p.iter().map(|s| s.unsigned_abs()).max().unwrap() as f32 / 32768.0;
        let whole = |pcm: &[i16], db| render(pcm, 48000, 1, &Edit { start: 0.0, end: 30.0, db });
        let up = whole(&pcm, 12.0);
        assert!((0.85..=0.891).contains(&peak(&up)), "{}", peak(&up));
        assert!((peak(&up[..20000]) - 0.398).abs() < 0.01, "{}", peak(&up[..20000]));
        assert!((peak(&whole(&pcm, -6.0)) - 0.401).abs() < 0.01);
        let full: Vec<i16> = (0..4800).map(at(1.0)).collect();
        assert!(peak(&whole(&full, 1.0)) >= peak(&full) - 0.01, "turning a full file up never makes it quieter");
    }

    #[test]
    fn loudness_reads_the_standards_test_tones() {
        let tone = |rate: u32, ch: usize, dbfs: f64, secs: f64| -> Vec<i16> {
            let amp = 10f64.powf(dbfs / 20.0) * 32767.0;
            (0..(rate as f64 * secs) as usize).flat_map(|i| std::iter::repeat_n(((i as f64 * 997.0 * std::f64::consts::TAU / rate as f64).sin() * amp).round() as i16, ch)).collect()
        };
        for rate in [48000, 44100, 24000] {
            // BS.1770: a full scale 997 Hz tone in one channel is -3.01 LUFS, in both 0 LUFS
            for (ch, dbfs, want) in [(1u16, 0.0, -3.01), (2, -23.0, -23.0), (2, -33.0, -33.0)] {
                let got = loudness(&tone(rate, ch as usize, dbfs, 2.0), rate, ch).unwrap();
                assert!((got - want).abs() < 0.15, "{rate} Hz, {ch} channels at {dbfs}: {got} against {want}");
            }
        }
        let mut quiet_end = tone(48000, 1, -20.0, 2.0);
        let alone = loudness(&quiet_end, 48000, 1).unwrap();
        quiet_end.extend(vec![0i16; 48000 * 4]);
        assert!((loudness(&quiet_end, 48000, 1).unwrap() - alone).abs() < 0.5, "silence after it does not count");
        assert!(loudness(&tone(48000, 1, -20.0, 0.05), 48000, 1).is_some(), "a click is measured whole");
        assert_eq!([loudness(&[0; 48000], 48000, 1), loudness(&[], 48000, 1)], [None, None]);
    }

    #[test]
    fn a_matched_sound_is_as_loud_as_the_original() {
        let noisy = |amp: f64, secs: f64| -> Vec<i16> { // a decaying hit, as most of these sounds are
            (0..(48000.0 * secs) as usize).map(|i| { let t = i as f64 / 48000.0; ((t * 700.0 * std::f64::consts::TAU).sin() * (-t * 3.0).exp() * amp * 32767.0) as i16 }).collect()
        };
        let edit = Edit { start: 0.1, end: 1.0, db: 5.0 };
        let heard = |pcm: &[i16], db| loudness(&render(pcm, 48000, 1, &Edit { db, ..edit }), 48000, 1).unwrap();
        for (mine, target) in [(0.9, -30.0), (0.1, -25.0), (0.3, -14.0)] {
            let pcm = noisy(mine, 1.5);
            let m = match_volume(target, &pcm, 48000, 1, edit).unwrap();
            assert!(!m.short && (heard(&pcm, m.db) - target).abs() <= 0.75 && (m.db * 2.0).fract() == 0.0, "{mine} to {target}: {m:?}, heard {}", heard(&pcm, m.db));
        }
        assert_eq!(match_volume(-8.0, &noisy(0.02, 1.5), 48000, 1, edit), Some(Match { db: 12.0, short: true }), "too quiet to reach it: as loud as it goes, and said");
        assert_eq!(match_volume(-20.0, &[0; 48000], 48000, 1, edit), None);
    }

    #[test]
    fn the_list_is_never_seen_half_written() {
        let d = tempfile::tempdir().unwrap();
        let (dir, file) = (d.path().to_path_buf(), d.path().join("names.json"));
        let full: BTreeMap<String, String> = slots().into_iter().map(|s| (s.id, "x".repeat(200))).collect();
        save_names(&dir, &full).unwrap();
        std::thread::scope(|t| {
            let saves = t.spawn(|| for _ in 0..300 { save_names(&dir, &full).unwrap() });
            while !saves.is_finished() {
                // Windows can refuse a read or find no file during the swap, the app never reads then: one() is held
                let Ok(seen) = std::fs::read(&file) else { continue };
                assert_eq!(serde_json::from_slice::<BTreeMap<String, String>>(&seen).ok().map(|n| n.len()), Some(full.len()), "{} bytes", seen.len());
            }
        });
    }

    #[test]
    fn sounds_saved_side_by_side_all_stay_in_the_list() {
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        std::thread::scope(|t| {
            for part in all[..64].chunks(8) {
                t.spawn(move || part.iter().for_each(|s| { let _ = put(dir, &s.id, s.id.clone(), b"wav", None); }));
            }
        });
        assert_eq!(filled(dir).unwrap().len(), 64);
        std::thread::scope(|t| {
            for part in all[..60].chunks(6) {
                t.spawn(move || part.iter().for_each(|s| clear(dir, &s.id).unwrap()));
            }
        });
        assert_eq!(ids(dir), (all[60..64].iter().map(|s| s.id.clone()).collect::<BTreeSet<_>>().into_iter().collect(), all[60..64].iter().map(|s| s.id.clone()).collect::<BTreeSet<_>>().into_iter().collect()));
    }

    #[cfg(windows)]
    #[test]
    fn a_list_that_cannot_be_read_is_never_taken_for_an_empty_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (dir, all) = (d.path(), slots());
        put(dir, &all[0].id, "a.wav".into(), b"a", None).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("names.json")).unwrap();
        assert!(put(dir, &all[1].id, "b.wav".into(), b"b", None).is_err());
        assert!(filled(dir).is_err() && chosen(dir).is_err() && clear(dir, &all[0].id).is_err());
        drop(held);
        assert_eq!(ids(dir).0, vec![all[0].id.clone()]);
        assert_eq!(std::fs::read(wav_in(dir, &all[0].id)).unwrap(), b"a", "nothing is removed before the list is read");
    }

    #[test]
    fn panther_dash_and_resets_use_separate_sounds_across_skins() {
        let all = slots();
        let dash = all.iter().find(|s| s.id == "black-panther-dash").unwrap();
        let reset = all.iter().find(|s| s.id == "black-panther-dash-reset").unwrap();
        let wems = [b"dash".to_vec(), b"reset".to_vec()];
        let picks = bank_picks([dash, reset].into_iter(), &wems, &[]);
        assert_eq!(picks.len(), 2);
        let base = &picks["wwiseaudio/bnk_sfx_1026001.bnk"];
        assert_eq!(base.len(), 2);
        assert_eq!(base[0], (&[140497829, 427496447, 523736418][..], &b"dash"[..]));
        assert_eq!(base[1], (&[486102221, 393690502, 47046378][..], &b"reset"[..]));
        assert_eq!(picks["wwiseaudio/bnk_sfx_1026501.bnk"], [(&[124451881, 652473522, 646723025][..], &b"reset"[..])]);
    }

    #[test]
    fn one_deadpool_line_beats_the_slot_for_all_four() {
        let all = slots();
        let place = |id: &str| all.iter().position(|s| s.id == id).unwrap();
        for (whole, lines) in [("ult-1057-team", ["0554", "0556", "0618", "0620"]), ("ult-1057-enemy", ["0555", "0557", "0619", "0621"])] {
            let whole = place(whole);
            let lines = lines.map(|l| place(&format!("deadpool-{l}")));
            assert!(lines.iter().all(|l| *l < whole), "put_sounds keeps the first sound for a line");
            let of = |i: usize| all[i].sounds.iter().copied().collect::<BTreeSet<_>>();
            assert_eq!(lines.iter().flat_map(|l| of(*l)).collect::<BTreeSet<_>>(), of(whole), "every line of the set has its own slot");
        }
    }

    #[test]
    fn slot_table_is_whole() {
        let s = slots();
        assert_eq!(s.len(), 176);
        assert!(s.iter().all(|s| !s.sounds.is_empty() && !s.banks.is_empty()));
    }
}
