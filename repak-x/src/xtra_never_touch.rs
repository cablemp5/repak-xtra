//! repakxtra: screen shake and FOV slider mods, which the Mod Updater never touches. A mod counts as one when the app's
//! own listing of it (its details) shows an FOV slider package or a screen shake package. Such a mod gets no Needs
//! update from the updater's verdicts (xtra_broken hand_out), and the Mod Updater refuses it at its door, changing
//! nothing on disk. A mod whose listing cannot be read is treated as today: no badge it cannot prove.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the Mod Updater says when it refuses one.
pub(crate) const REFUSED: &str = "The Mod Updater never changes a screen shake or FOV slider mod, so it left this one as it is.";

/// A file as the game knows it, lowercase, from its mount root on: "Marvel/Content/FOV/X.uasset", "Marvel_New/Content/...",
/// "/Game/FOV/X.uasset" and "../../../Marvel/Content/..." all become "fov/x.uasset". Only the game's own roots count:
/// None for a path under any other root, or none (unsure is no mark).
fn game_key(file: &str) -> Option<String> {
    let k = file.replace('\\', "/").to_ascii_lowercase();
    let segs: Vec<&str> = k.split('/').filter(|s| !s.is_empty() && *s != "." && *s != "..").collect();
    match segs.as_slice() {
        ["game", rest @ ..] => Some(rest.join("/")),
        [root, "content", rest @ ..] if ["marvel", "marvel_new"].contains(root) => Some(rest.join("/")),
        _ => None,
    }
}

/// The package a file belongs to, by its .uasset (a .uexp or .ubulk half is the same asset). None for a file that is no package.
#[allow(clippy::case_sensitive_file_extension_comparisons)] // `key` is a game_key, lowercased already
fn package_key(key: &str) -> Option<String> {
    if key.ends_with(".uasset") || key.ends_with(".umap") {
        return Some(key.to_string());
    }
    [".uexp", ".ubulk", ".uptnl"].iter().find_map(|x| key.strip_suffix(x)).map(|stem| format!("{stem}.uasset"))
}

/// A camera shake of the game (CameraShake_*, 2206CameraShakeClass, camera_shake, and CS_ files in a CameraShake
/// folder), never a recoil one, nor a picture, material, model or effect whose name holds the word.
#[allow(clippy::case_sensitive_file_extension_comparisons)] // `key` is a game_key, lowercased already
fn is_shake(key: &str) -> bool {
    let (folder, name) = key.rsplit_once('/').unwrap_or(("", key));
    if !name.ends_with(".uasset") || name.contains("recoil") || ["t_", "m_", "mi_", "mf_", "sk_", "sm_", "ns_", "ne_"].iter().any(|p| name.starts_with(p)) {
        return false;
    }
    ["camerashake", "camera_shake"].iter().any(|w| name.contains(w)) || (folder.split('/').any(|f| f == "camerashake") && (name.starts_with("cs_") || name.contains("_cs_")))
}

/// An FOV slider's own Blueprints: the game's FOV folder at the root of its content.
#[allow(clippy::case_sensitive_file_extension_comparisons)] // `key` is a game_key, lowercased already
fn is_fov(key: &str) -> bool {
    key.starts_with("fov/") && (key.ends_with(".uasset") || key.ends_with(".umap"))
}

/// Whether a mod with these files (its listing) is one the Mod Updater never touches. Pure.
pub(crate) fn never_touch(files: &[String]) -> bool {
    files.iter().filter_map(|f| package_key(&game_key(f)?)).any(|k| is_fov(&k) || is_shake(&k))
}

/// The refusal, marked refused and tagged [never] so the window tells it apart (no retry, the rest go on). The tag is never
/// shown (pipeline.ts refusal).
pub(crate) fn refusal() -> String {
    crate::xtra_ops::refused(format!("[never] {REFUSED}"))
}

/// One index of a mod as written: its mount point and the paths under it. A .utoc's paths carry their mount root
/// already ("../../../Marvel/Content/..."), so its mount is empty. A .pak's paths are under its mount point.
#[derive(Debug, Default, Clone)]
pub(crate) struct Listing {
    pub mount: String,
    pub files: Vec<String>,
}

impl Listing {
    /// Each path with its mount point in front: a .pak mounted at ../../../Marvel/Content/FOV/ listing BP_X.uasset is
    /// ../../../Marvel/Content/FOV/BP_X.uasset.
    fn paths(&self) -> Vec<String> {
        let m = self.mount.replace('\\', "/");
        let m = m.trim();
        if m.is_empty() || m == "/" {
            return self.files.clone();
        }
        let m = if m.ends_with('/') { m.to_string() } else { format!("{m}/") };
        self.files.iter().map(|f| format!("{m}{}", f.replace('\\', "/").trim_start_matches('/'))).collect()
    }
}

/// One index of a mod read now: Err when it cannot be read. Passed in, so the tests run without the native reader.
pub(crate) type Read<'a> = &'a dyn Fn(&Path) -> Result<Listing, String>;

/// The native reader, through the crash-loop guard, never a cached listing. A reader that cannot start (its library
/// missing) panics: that is an index not read, never a crash of the command.
pub(crate) fn native_read(index: &Path) -> Result<Listing, String> {
    let _reading = crate::xtra_parse_guard::reading(index, &format!("{:?}", crate::mod_fingerprint(index)))?;
    let p = index.to_path_buf();
    std::panic::catch_unwind(move || {
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) {
            return crate::utoc_utils::list_raw(&p).map(|files| Listing { mount: String::new(), files });
        }
        let s = p.to_str().ok_or("The mod's name cannot be read")?;
        uasset_toolkit::list_pak(s, Some(crate::install_mod::AES_KEY_HEX), None)
            .map(|l| Listing { mount: l.mount_point, files: l.files.into_iter().map(|e| e.path).collect() })
            .map_err(|e| e.to_string())
    })
    .unwrap_or_else(|_| Err("The mod's files could not be read".into()))
}

/// The mods `touched` belongs to, each once, with the indexes that say what it is: every main file under any of its
/// names (on, off, .pak.bak_repak, .pak_disabled) and its .utoc, the ones that exist, all of them (the same set the
/// Library's listing reads, the .pak of a hybrid too). Which mod a file is comes from xtra_bundle::owner, the rule the
/// placement moves by: an older tool's X.pak.bak_repak beside X.pak.utoc is the mod X.pak's. A mod none of whose files
/// exist is left out (nothing of it moves). One with files but no index (a lone .ucas), or a file whose mod cannot be
/// told, has none, so it cannot be told.
fn bundles(touched: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for f in touched {
        let Some(base) = crate::xtra_bundle::owner(f) else {
            out.push(Vec::new()); // whose it is cannot be told: unknown
            continue;
        };
        if seen.iter().any(|b| crate::xtra_bundle::same_name(b, &base)) {
            continue;
        }
        seen.push(base.clone());
        // a file under one of its names whose mod cannot be told (an older tool's X.pak.bak_repak with both X.utoc and
        // X.pak.utoc beside it) could be this mod's: unknown, whichever of the two bases asks
        if crate::xtra_bundle::foreign_files(&base).iter().any(|p| crate::xtra_bundle::owner(p).is_none()) {
            out.push(Vec::new());
            continue;
        }
        let files = crate::xtra_bundle::bundle_files(&base);
        let idx: Vec<PathBuf> = files.iter().filter(|p| crate::xtra_bundle::is_main(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc"))).cloned().collect();
        if !idx.is_empty() || !files.is_empty() || f.exists() {
            out.push(idx);
        }
    }
    out
}

/// What one mod is by its indexes read now. A protected package in any index that reads wins (Some(true)), whatever
/// the others say. Unknown (None) only when none proves it and one cannot be read, or the mod has no index. Else Some(false).
fn is_utoc(i: &Path) -> bool {
    i.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc"))
}

fn classify(idx: &[PathBuf], read: Read) -> Option<bool> {
    if idx.is_empty() {
        return None;
    }
    let mut unread = false;
    let has_utoc = idx.iter().any(|i| is_utoc(i));
    for i in idx {
        match read(i) {
            Ok(l) if never_touch(&l.paths()) => return Some(true),
            // an index that lists nothing proves nothing: a .utoc, or the .pak of a mod with no .utoc, is unread then. An
            // IoStore stub beside a .utoc that reads lists nothing of its own, which is fine
            Ok(l) if l.files.is_empty() && (is_utoc(i) || !has_utoc) => unread = true,
            Ok(_) => {}
            Err(_) => unread = true,
        }
    }
    (!unread).then_some(false)
}

/// What the Mod Updater says when it cannot read or tell a mod's files at the moment it would change them.
pub(crate) const UNSURE: &str = "The Mod Updater could not read this mod's files to make sure it is no screen shake or FOV slider mod, so it left it as it is. Try again.";
/// What it says when a file it would put in place would land on another file.
pub(crate) const OCCUPIED: &str = "Another file is already where the Mod Updater would put this one, so it left both as they are. Move one of them, then try again.";

/// What the door gives: the only way the Mod Updater's code changes a mod's files (xtra_vfx place_with and switch,
/// xtra_encrypt decrypt_with). Only `guarded` makes one, so no change can skip it. A rename never replaces.
pub(crate) struct Pass(());

impl Pass {
    pub(crate) fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        crate::xtra_bundle::move_new(from, to)
    }
    pub(crate) fn discard(&self, trash: &Path, f: &Path) -> std::io::Result<()> {
        crate::xtra_trash::discard(trash, f)
    }
    pub(crate) fn put_back(&self, trash: &Path, f: &Path) -> std::io::Result<()> {
        crate::xtra_trash::put_back(trash, f)
    }
    pub(crate) fn replace_all(&self, moves: &[(PathBuf, PathBuf)]) -> Result<Option<String>, String> {
        crate::xtra_bundle::replace_all(moves)
    }
}

/// A pass for a test that is not about the door.
#[cfg(test)]
pub(crate) fn pass_for_tests() -> Pass {
    Pass(())
}

/// The one door every file change the Mod Updater makes goes through (placement, Recently deleted, decrypt's swap, and
/// turning a mod off or on), called under the mutation gate right before the change. Every mod `touched` is read now,
/// never from a cache. Refused: a never-touch mod (tagged [never]), one that cannot be read or told (UNSURE, Try again),
/// and a destination in `dest_occupied` that is taken, whatever Allow mod overwrite says.
pub(crate) fn guarded(touched: &[PathBuf], dest_occupied: &[PathBuf]) -> Result<Pass, String> {
    guarded_with(touched, dest_occupied, &native_read)
}

/// `guarded` with its reader passed in.
pub(crate) fn guarded_with(touched: &[PathBuf], dest_occupied: &[PathBuf], read: Read) -> Result<Pass, String> {
    if dest_occupied.iter().any(|d| d.exists()) {
        return Err(crate::xtra_ops::refused(OCCUPIED));
    }
    for idx in bundles(touched) {
        match classify(&idx, read) {
            Some(false) => {}
            Some(true) => return Err(refusal()),
            None => return Err(crate::xtra_ops::refused(UNSURE)),
        }
    }
    Ok(Pass(()))
}

/// One mod's answer for the window and the pipeline: "never", "ordinary", or "unknown" (it cannot be told now).
#[derive(serde::Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    path: String,
    state: &'static str,
}

/// Each of `mod_paths`, read now: one that cannot be told is "unknown", never a "no", and never hides the others' answers.
fn answer_with(mod_paths: &[String], read: Read) -> Vec<Answer> {
    mod_paths
        .iter()
        .map(|p| {
            let idx = bundles(&[PathBuf::from(p)]).into_iter().next().unwrap_or_default();
            let state = match classify(&idx, read) {
                Some(true) => "never",
                Some(false) => "ordinary",
                None => "unknown",
            };
            Answer { path: p.clone(), state }
        })
        .collect()
}

/// The scan a notice answer belongs to (xtra_broken_mods starts one each time).
static SCAN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A new check of the Library: an answer that was not known is read again in it.
pub(crate) fn new_scan() {
    SCAN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The mod at `path` for its notice (xtra_broken hand_out): Some(true) never-touch, Some(false) ordinary, None when it
/// cannot be told now. Read from its own files with the mount root kept (the relink hash keeps its own reading,
/// xtra_fingerprints.rs). A known answer is kept while its indexes keep their size and time, an unknown one only for this
/// scan, so the next check reads it again.
pub(crate) fn never_touch_at(path: &Path) -> Option<bool> {
    cached_with(path, &native_read)
}

/// Whether a notice answer keeps the mod from Needs update: never-touch, or not known (never a Needs update for a mod that
/// may be a screen shake or FOV slider mod).
pub(crate) fn no_needs_update(answer: Option<bool>) -> bool {
    answer != Some(false)
}

fn cached_with(path: &Path, read: Read) -> Option<bool> {
    type Seen = std::collections::HashMap<PathBuf, (String, Option<bool>, u64)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let scan = SCAN.load(std::sync::atomic::Ordering::Relaxed);
    let idx = bundles(&[path.to_path_buf()]).into_iter().next().unwrap_or_default();
    let id: String = idx.iter().map(|p| format!("{}|{:?};", p.display(), crate::xtra_broken::file_stamp(p))).collect();
    let key = crate::xtra_bundle::base(path);
    if let Some((was, answer, seen)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(&key) {
        if *was == id && (answer.is_some() || *seen == scan) {
            return *answer;
        }
    }
    let answer = classify(&idx, read);
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key, (id, answer, scan));
    answer
}

/// Each of `mod_paths` as the Mod Updater sees it, read now: the window and the pipeline ask before anything is read or
/// changed. One answer per path ("never", "ordinary", "unknown").
#[tauri::command]
pub async fn xtra_vfx_never_touch(mod_paths: Vec<String>) -> Result<Vec<Answer>, String> {
    crate::blocking(move || Ok(answer_with(&mod_paths, &native_read))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(f: &[&str]) -> Vec<String> {
        f.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_never_touch_mod_is_known_by_its_listing() {
        for root in ["Marvel/Content/FOV/", "Marvel_New/Content/FOV/", "/Game/FOV/", "../../../Marvel/Content/FOV/"] {
            assert!(never_touch(&v(&[&format!("{root}BP_FovSettingsHandler.uasset")])), "{root}");
        }
        assert!(never_touch(&v(&["/Game/Marvel/AbilitySystem/1039/CameraShake_103912_Hit03.uasset"])));
        assert!(never_touch(&v(&["Marvel/Content/FOV/BP_Fov.uexp"])), "an FOV slider's .uexp alone");
        assert!(!never_touch(&v(&["Marvel/Content/Marvel/VFX/Materials/MI_NoShake_Glow.uasset", "Marvel/Content/Marvel/UI/FOV/WBP_Fov.uasset"])), "by name or a deeper folder: no");
        assert!(!never_touch(&v(&["OtherProject/Content/FOV/BP_Test.uasset", "/Game/Marvel/Weapons/CameraShake_Recoil_1045.uasset"])), "another project, recoil");
    }

    /// A reader for fixtures: a file's text is its listing, one path a line, an "@<mount>" first line its mount point
    /// (given apart from the paths, as the .pak reader gives it), and "!" cannot be read.
    pub(crate) fn fake(p: &Path) -> Result<Listing, String> {
        let t = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        if t == "!" {
            return Err("unreadable".into());
        }
        let mut lines: Vec<String> = t.lines().map(String::from).collect();
        let mount = if lines.first().is_some_and(|l| l.starts_with('@')) { lines.remove(0)[1..].to_string() } else { String::new() };
        Ok(Listing { mount, files: lines })
    }

    fn put(d: &Path, name: &str, listing: &str) -> PathBuf {
        let p = d.join(name);
        std::fs::write(&p, listing).unwrap();
        p
    }

    const FOV: &str = "../../../Marvel/Content/FOV/BP_FovSettingsHandler.uasset";
    const SHAKE: &str = "Marvel/Content/Marvel/AbilitySystem/CameraShake_1.uasset";
    const GLOW: &str = "../../../Marvel/Content/Marvel/VFX/MI_Glow.uasset";

    #[test]
    fn a_folder_under_no_mount_root_the_game_knows_is_not_the_games() {
        // a path with no game root (another project, or none) never counts as the game's FOV folder: unsure is no mark
        for f in ["../../../FOV/BP_Test.uasset", "FOV/BP_Test.uasset", "Engine/Content/FOV/BP_Test.uasset", "Other/FOV/CameraShake_X.uasset", "../../../OtherProject/Content/FOV/BP_Test.uasset"] {
            assert!(!never_touch(&v(&[f])), "{f}");
        }
    }

    #[test]
    fn a_lone_off_name_still_goes_through_the_door() {
        // every main name a mod can have is read, not the first of a few: .pak_disabled and .pak.bak_repak alone too
        for name in ["A_9999999_P.pak_disabled", "A_9999999_P.pak.bak_repak", "A_9999999_P.bak_repak"] {
            let d = tempfile::tempdir().unwrap();
            let f = put(d.path(), name, FOV);
            assert_eq!(guarded_with(&[f], &[], &fake).err(), Some(refusal()), "{name}");
        }
    }

    #[test]
    fn a_hybrids_pak_part_is_read_as_well_as_its_utoc() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "H_9999999_P.utoc", GLOW);
        put(d.path(), "H_9999999_P.ucas", "");
        let pak = put(d.path(), "H_9999999_P.pak", SHAKE);
        assert_eq!(guarded_with(&[pak.clone()], &[], &fake).err(), Some(refusal()), "the camera shake in its .pak");
        std::fs::write(&pak, GLOW).unwrap();
        assert!(guarded_with(&[pak], &[], &fake).is_ok());
    }

    #[test]
    fn unsure_or_a_taken_destination_is_refused_at_the_change() {
        let d = tempfile::tempdir().unwrap();
        let e = |r: Result<Pass, String>| r.err();
        let unreadable = put(d.path(), "U_9999999_P.pak", "!");
        assert_eq!(e(guarded_with(&[unreadable], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)), "a listing that cannot be read now");
        let lone = put(d.path(), "L_9999999_P.ucas", "");
        assert_eq!(e(guarded_with(&[lone], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)), "a lone .ucas cannot be told");
        let ok = put(d.path(), "O_9999999_P.pak", GLOW);
        let taken = put(d.path(), "O_9999999_P.bak_repak", GLOW);
        assert_eq!(e(guarded_with(&[ok.clone()], &[taken], &fake)), Some(crate::xtra_ops::refused(OCCUPIED)), "whatever Allow mod overwrite says");
        assert!(guarded_with(&[ok], &[d.path().join("Free_9999999_P.pak")], &fake).is_ok());
        assert!(guarded_with(&[d.path().join("Gone_9999999_P.pak")], &[], &fake).is_ok(), "nothing of a mod that is not there moves");
    }

    #[test]
    fn a_pak_reads_with_its_mount_point() {
        // a .pak mounted at the game's FOV folder listing BP_X.uasset is an FOV slider: the reader gives the two apart
        let d = tempfile::tempdir().unwrap();
        let pak = put(d.path(), "M_9999999_P.pak", "@../../../Marvel/Content/FOV/\nBP_X.uasset");
        assert_eq!(guarded_with(&[pak], &[], &fake).err(), Some(refusal()));
        let other = put(d.path(), "N_9999999_P.pak", "@../../../OtherProject/Content/FOV/\nBP_X.uasset");
        assert!(guarded_with(&[other], &[], &fake).is_ok(), "another project's mount is not the game's");
        let joined = Listing { mount: "../../../Marvel/Content".into(), files: vec!["/FOV/BP_X.uasset".into()] }.paths();
        assert_eq!(joined, vec!["../../../Marvel/Content/FOV/BP_X.uasset".to_string()]);
    }

    #[test]
    fn a_readable_index_that_proves_it_wins_over_an_unreadable_one() {
        // the .utoc proves an FOV slider, the .pak stub cannot be read: never-touch, not unknown, and no Needs update
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "H_9999999_P.utoc", FOV);
        put(d.path(), "H_9999999_P.ucas", "");
        let pak = put(d.path(), "H_9999999_P.pak", "!");
        assert_eq!(guarded_with(&[pak.clone()], &[], &fake).err(), Some(refusal()));
        assert_eq!(cached_with(&pak, &fake), Some(true), "the notice shows no Needs update for it");
        // nothing proves it and one cannot be read: unknown
        put(d.path(), "K_9999999_P.utoc", GLOW);
        let stub = put(d.path(), "K_9999999_P.pak", "!");
        assert_eq!(guarded_with(&[stub], &[], &fake).err(), Some(crate::xtra_ops::refused(UNSURE)));
    }

    #[test]
    fn an_action_check_answers_each_mod_on_its_own() {
        let d = tempfile::tempdir().unwrap();
        let s = |p: PathBuf| p.to_string_lossy().to_string();
        let (fov, glow, junk) = (s(put(d.path(), "F_9999999_P.pak", FOV)), s(put(d.path(), "G_9999999_P.pak", GLOW)), s(put(d.path(), "J_9999999_P.pak", "!")));
        let got: Vec<(String, &str)> = answer_with(&[fov.clone(), junk.clone(), glow.clone()], &fake).into_iter().map(|a| (a.path, a.state)).collect();
        assert_eq!(got, vec![(fov, "never"), (junk, "unknown"), (glow, "ordinary")], "one that cannot be told hides no other answer");
    }

    #[test]
    fn the_notice_reads_each_mod_once_while_its_files_stay_the_same() {
        // a known answer is kept while its files stay the same. An unknown one is kept for this scan only, and it never
        // gives a Needs update
        let d = tempfile::tempdir().unwrap();
        let junk = put(d.path(), "C_9999999_P.pak", "!");
        let glow = put(d.path(), "G_9999999_P.pak", GLOW);
        let reads = std::cell::Cell::new(0);
        let counting = |p: &Path| {
            reads.set(reads.get() + 1);
            fake(p)
        };
        new_scan();
        assert_eq!(cached_with(&junk, &counting), None);
        assert_eq!(cached_with(&junk, &counting), None);
        assert_eq!(reads.get(), 1, "once in a scan");
        assert!(no_needs_update(None) && no_needs_update(Some(true)) && !no_needs_update(Some(false)), "unknown never shows Needs update");
        new_scan();
        assert_eq!(cached_with(&junk, &counting), None);
        assert_eq!(reads.get(), 2, "read again at the next scan");
        assert_eq!(cached_with(&glow, &counting), Some(false));
        new_scan();
        assert_eq!(cached_with(&glow, &counting), Some(false));
        assert_eq!(reads.get(), 3, "a known answer is kept over scans");
        std::fs::write(&junk, FOV).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&junk).unwrap().set_modified(later).unwrap();
        assert_eq!(cached_with(&junk, &counting), Some(true), "a changed file is read again");
    }

    #[test]
    fn the_notice_keeps_the_mount_root() {
        // another project's FOV folder is no mark on the notice either, and the relink hash keeps its own reading
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "P_9999999_P.utoc", "../../../OtherProject/Content/FOV/BP_Test.uasset");
        let other = put(d.path(), "P_9999999_P.pak", "");
        assert_eq!(cached_with(&other, &fake), Some(false));
        put(d.path(), "M_9999999_P.utoc", FOV);
        let game = put(d.path(), "M_9999999_P.pak", "");
        assert_eq!(cached_with(&game, &fake), Some(true));
        assert_eq!(cached_with(&put(d.path(), "X_9999999_P.pak", "!"), &fake), None, "unreadable: unknown, never a no");
    }

    #[test]
    fn an_index_that_lists_nothing_proves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let e = |r: Result<Pass, String>| r.err();
        // an empty .utoc
        put(d.path(), "E_9999999_P.utoc", "");
        let pak = put(d.path(), "E_9999999_P.pak", GLOW);
        assert_eq!(e(guarded_with(&[pak], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)));
        // an empty .pak with no .utoc
        let lone = put(d.path(), "P_9999999_P.pak", "");
        assert_eq!(e(guarded_with(&[lone], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)));
        // an IoStore stub listing nothing beside a .utoc that reads: fine
        put(d.path(), "S_9999999_P.utoc", GLOW);
        let stub = put(d.path(), "S_9999999_P.pak", "");
        assert!(guarded_with(&[stub], &[], &fake).is_ok());
    }

    #[test]
    fn an_older_tools_off_copy_is_read_with_its_own_container() {
        // A_UPDATED_9999999_P.pak.bak_repak beside A_UPDATED_9999999_P.pak.utoc is the mod A_UPDATED_9999999_P.pak: its
        // container is the one read, not a .utoc named for A_UPDATED_9999999_P
        let d = tempfile::tempdir().unwrap();
        let off = put(d.path(), "A_UPDATED_9999999_P.pak.bak_repak", GLOW);
        put(d.path(), "A_UPDATED_9999999_P.pak.utoc", FOV);
        put(d.path(), "A_UPDATED_9999999_P.pak.ucas", "");
        assert_eq!(guarded_with(&[off.clone()], &[], &fake).err(), Some(refusal()));
        put(d.path(), "A_UPDATED_9999999_P.utoc", GLOW);
        assert_eq!(guarded_with(&[off], &[], &fake).err(), Some(crate::xtra_ops::refused(UNSURE)), "both containers there: whose it is cannot be told");
    }

    #[test]
    fn a_main_whose_mod_cannot_be_told_is_unknown_for_either_mod() {
        // A.utoc and A.pak.utoc both beside an older tool's A.pak.bak_repak, which holds an FOV slider: asked from A or
        // from A.pak, the door cannot tell whose it is
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "A_9999999_P.utoc", GLOW);
        put(d.path(), "A_9999999_P.ucas", "");
        let dotted = put(d.path(), "A_9999999_P.pak.utoc", GLOW);
        put(d.path(), "A_9999999_P.pak.ucas", "");
        put(d.path(), "A_9999999_P.pak.bak_repak", FOV);
        for asked in [d.path().join("A_9999999_P.utoc"), dotted] {
            assert_eq!(guarded_with(&[asked.clone()], &[], &fake).err(), Some(crate::xtra_ops::refused(UNSURE)), "{}", asked.display());
        }
    }

    #[test]
    fn the_mod_updater_refuses_a_never_touch_mod_at_its_door() {
        let d = tempfile::tempdir().unwrap();
        for (name, listing) in [("F_9999999_P.pak", FOV.to_string()), ("S_9999999_P.pak", format!("{SHAKE}\n{GLOW}"))] {
            let f = put(d.path(), name, &listing);
            assert!(guarded_with(&[f], &[], &fake).err().is_some_and(|e| e == format!("[refused] [never] {REFUSED}")), "{name}");
        }
        assert!(guarded_with(&[put(d.path(), "G_9999999_P.pak", GLOW)], &[], &fake).is_ok());
    }
}
