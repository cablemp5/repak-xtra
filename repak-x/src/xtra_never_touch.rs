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

/// One index of a mod read as written: a .utoc's paths (mount root and all) or a main file's .pak listing. Err when it
/// cannot be read. Passed in, so the tests run without the native reader.
pub(crate) type Read<'a> = &'a dyn Fn(&Path) -> Result<Vec<String>, String>;

/// The native reader, through the crash-loop guard, never a cached listing. A reader that cannot start (its library
/// missing) panics: that is an index not read, never a crash of the command.
pub(crate) fn native_read(index: &Path) -> Result<Vec<String>, String> {
    let _reading = crate::xtra_parse_guard::reading(index, &format!("{:?}", crate::mod_fingerprint(index)))?;
    let p = index.to_path_buf();
    std::panic::catch_unwind(move || {
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) {
            return crate::utoc_utils::list_raw(&p);
        }
        let s = p.to_str().ok_or("The mod's name cannot be read")?;
        uasset_toolkit::list_pak(s, Some(crate::install_mod::AES_KEY_HEX), None).map(|l| l.files.into_iter().map(|e| e.path).collect()).map_err(|e| e.to_string())
    })
    .unwrap_or_else(|_| Err("The mod's files could not be read".into()))
}

/// The mods `touched` belongs to, each once, with the indexes that say what it is: every main file under any of its
/// names (on, off, .pak.bak_repak, .pak_disabled) and its .utoc, the ones that exist, all of them (the same set the
/// Library's listing reads, the .pak of a hybrid too). A mod none of whose files exist is left out (nothing of it moves).
/// One with files but no index (a lone .ucas) has none, so it cannot be told.
fn bundles(touched: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for f in touched {
        let base = crate::xtra_bundle::base(f);
        if seen.iter().any(|b| crate::xtra_bundle::same_name(b, &base)) {
            continue;
        }
        seen.push(base);
        let mut idx: Vec<PathBuf> = crate::xtra_bundle::mains(f).into_iter().filter(|p| p.is_file()).collect();
        let utoc = crate::xtra_bundle::companion(f, "utoc");
        if utoc.is_file() {
            idx.push(utoc);
        }
        if !idx.is_empty() || f.exists() || crate::xtra_bundle::companion(f, "ucas").is_file() {
            out.push(idx);
        }
    }
    out
}

/// What one mod is by its indexes read now: Some(true) never-touch, Some(false) not, None when one cannot be read or it
/// has none (unknown is never "no").
fn classify(idx: &[PathBuf], read: Read) -> Option<bool> {
    if idx.is_empty() {
        return None;
    }
    let mut files = Vec::new();
    for i in idx {
        files.extend(read(i).ok()?);
    }
    Some(never_touch(&files))
}

/// What the Mod Updater says when it cannot read or tell a mod's files at the moment it would change them.
pub(crate) const UNSURE: &str = "The Mod Updater could not read this mod's files to make sure it is no screen shake or FOV slider mod, so it left it as it is. Try again.";
/// What it says when a file it would put in place would land on another file.
pub(crate) const OCCUPIED: &str = "Another file is already where the Mod Updater would put this one, so it left both as they are. Move one of them, then try again.";

/// The one door every file change the Mod Updater makes goes through (placement, Recently deleted, decrypt's swap, and
/// turning a mod off or on), called under the mutation gate right before the change. Every mod `touched` is read now,
/// never from a cache. Refused: a never-touch mod (tagged [never]), one that cannot be read or told (UNSURE, Try again),
/// and a destination in `dest_occupied` that is taken, whatever Allow mod overwrite says.
pub(crate) fn guarded(touched: &[PathBuf], dest_occupied: &[PathBuf]) -> Result<(), String> {
    guarded_with(touched, dest_occupied, &native_read)
}

/// `guarded` with its reader passed in.
pub(crate) fn guarded_with(touched: &[PathBuf], dest_occupied: &[PathBuf], read: Read) -> Result<(), String> {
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
    Ok(())
}

/// The ones of `mod_paths` the Mod Updater never touches, each read now. One that cannot be read or told makes the whole
/// answer a refusal (UNSURE), never a "no": the pipeline stops before it extracts anything (pipeline.ts neverTouch).
fn answer_with(mod_paths: &[String], read: Read) -> Result<Vec<String>, String> {
    let mut never = Vec::new();
    for p in mod_paths {
        let idx = bundles(&[PathBuf::from(p)]).into_iter().next().unwrap_or_default();
        match classify(&idx, read) {
            Some(true) => never.push(p.clone()),
            Some(false) => {}
            None => return Err(crate::xtra_ops::refused(UNSURE)),
        }
    }
    Ok(never)
}

/// Whether the mod at `path` is never-touch, for its notice (xtra_broken hand_out): read from its own files with the
/// mount root kept (the relink hash keeps its own reading, xtra_fingerprints.rs), and kept while its indexes keep their
/// size and time. False when it cannot be read: no mark it cannot prove.
pub(crate) fn never_touch_at(path: &Path) -> bool {
    cached_with(path, &native_read)
}

fn cached_with(path: &Path, read: Read) -> bool {
    type Seen = std::collections::HashMap<PathBuf, (String, bool)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let idx = bundles(&[path.to_path_buf()]).into_iter().next().unwrap_or_default();
    let id: String = idx.iter().map(|p| format!("{}|{:?};", p.display(), crate::xtra_broken::file_stamp(p))).collect();
    let key = crate::xtra_bundle::base(path);
    if let Some((was, never)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(&key) {
        if *was == id {
            return *never;
        }
    }
    let Some(never) = classify(&idx, read) else { return false };
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key, (id, never));
    never
}

/// The ones of `mod_paths` the Mod Updater never touches: the window and the pipeline ask before anything is read or
/// changed. A refusal (UNSURE) when one cannot be told.
#[tauri::command]
pub async fn xtra_vfx_never_touch(mod_paths: Vec<String>) -> Result<Vec<String>, String> {
    crate::blocking(move || answer_with(&mod_paths, &native_read)).await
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

    /// A reader for fixtures: a file's text is its listing, one path a line, and "!" cannot be read.
    fn fake(p: &Path) -> Result<Vec<String>, String> {
        let t = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        if t == "!" { Err("unreadable".into()) } else { Ok(t.lines().map(String::from).collect()) }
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
            assert_eq!(guarded_with(&[f], &[], &fake), Err(refusal()), "{name}");
        }
    }

    #[test]
    fn a_hybrids_pak_part_is_read_as_well_as_its_utoc() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "H_9999999_P.utoc", GLOW);
        put(d.path(), "H_9999999_P.ucas", "");
        let pak = put(d.path(), "H_9999999_P.pak", SHAKE);
        assert_eq!(guarded_with(&[pak.clone()], &[], &fake), Err(refusal()), "the camera shake in its .pak");
        std::fs::write(&pak, GLOW).unwrap();
        assert_eq!(guarded_with(&[pak], &[], &fake), Ok(()));
    }

    #[test]
    fn unsure_or_a_taken_destination_is_refused_at_the_change() {
        let d = tempfile::tempdir().unwrap();
        let unreadable = put(d.path(), "U_9999999_P.pak", "!");
        assert_eq!(guarded_with(&[unreadable], &[], &fake), Err(crate::xtra_ops::refused(UNSURE)), "a listing that cannot be read now");
        let lone = put(d.path(), "L_9999999_P.ucas", "");
        assert_eq!(guarded_with(&[lone], &[], &fake), Err(crate::xtra_ops::refused(UNSURE)), "a lone .ucas cannot be told");
        let ok = put(d.path(), "O_9999999_P.pak", GLOW);
        let taken = put(d.path(), "O_9999999_P.bak_repak", GLOW);
        assert_eq!(guarded_with(&[ok.clone()], &[taken], &fake), Err(crate::xtra_ops::refused(OCCUPIED)), "whatever Allow mod overwrite says");
        assert_eq!(guarded_with(&[ok], &[d.path().join("Free_9999999_P.pak")], &fake), Ok(()));
        assert_eq!(guarded_with(&[d.path().join("Gone_9999999_P.pak")], &[], &fake), Ok(()), "nothing of a mod that is not there moves");
    }

    #[test]
    fn an_action_check_that_cannot_tell_says_so() {
        let d = tempfile::tempdir().unwrap();
        let s = |p: PathBuf| p.to_string_lossy().to_string();
        let (fov, glow, junk) = (s(put(d.path(), "F_9999999_P.pak", FOV)), s(put(d.path(), "G_9999999_P.pak", GLOW)), s(put(d.path(), "J_9999999_P.pak", "!")));
        assert_eq!(answer_with(&[fov.clone(), glow.clone()], &fake), Ok(vec![fov]));
        assert_eq!(answer_with(&[glow, junk], &fake), Err(crate::xtra_ops::refused(UNSURE)), "unknown, never a no");
    }

    #[test]
    fn the_notice_keeps_the_mount_root() {
        // another project's FOV folder is no mark on the notice either, and the relink hash keeps its own reading
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "P_9999999_P.utoc", "../../../OtherProject/Content/FOV/BP_Test.uasset");
        let other = put(d.path(), "P_9999999_P.pak", "");
        assert!(!cached_with(&other, &fake));
        put(d.path(), "M_9999999_P.utoc", FOV);
        let game = put(d.path(), "M_9999999_P.pak", "");
        assert!(cached_with(&game, &fake));
        assert!(!cached_with(&put(d.path(), "X_9999999_P.pak", "!"), &fake), "unreadable: no mark");
    }

    #[test]
    fn the_mod_updater_refuses_a_never_touch_mod_at_its_door() {
        let d = tempfile::tempdir().unwrap();
        for (name, listing) in [("F_9999999_P.pak", FOV.to_string()), ("S_9999999_P.pak", format!("{SHAKE}\n{GLOW}"))] {
            let f = put(d.path(), name, &listing);
            assert!(guarded_with(&[f], &[], &fake).is_err_and(|e| e == format!("[refused] [never] {REFUSED}")), "{name}");
        }
        assert!(guarded_with(&[put(d.path(), "G_9999999_P.pak", GLOW)], &[], &fake).is_ok());
    }
}
