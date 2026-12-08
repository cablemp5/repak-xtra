//! repakxtra: screen shake and FOV slider mods, which the Mod Updater never touches. A mod counts as one when the app's
//! own listing of it (its details) shows an FOV slider package or a screen shake package. Such a mod gets no Needs
//! update from the updater's verdicts (xtra_broken hand_out), and the Mod Updater refuses it at its door, changing
//! nothing on disk. A mod whose listing cannot be read is treated as today: no badge it cannot prove.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::AppState;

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

/// The Mod Updater's door: a refusal (marked refused, one plain sentence) for a never-touch mod.
pub(crate) fn door(files: &[String]) -> Result<(), String> {
    if never_touch(files) { Err(refusal()) } else { Ok(()) }
}

/// The door for an update of a mod (`mod_files`) that starts from another file (`source_files`, its kept original): both
/// are asked. Old rule: the mod only.
pub(crate) fn door_from(mod_files: &[String], source_files: &[String]) -> Result<(), String> {
    door(mod_files).and_then(|()| door(source_files))
}

/// door_from for the mod at `mod_path` and the file its update starts from (`source`), by the app's listings of both. One
/// that cannot be read is let through, as today.
pub(crate) fn door_at(mod_path: &Path, source: &Path, state: &Arc<Mutex<AppState>>) -> Result<(), String> {
    let files = |p: &Path| crate::compute_mod_details(&listing_file(p), state).map(|d| d.files).unwrap_or_default();
    door_from(&files(mod_path), &files(source))
}

/// The file whose listing says what the mod at `path` is: the exact copy asked about when it is a main file there (an off
/// copy is never read through the on one beside it), else its first main file.
fn listing_file(path: &Path) -> std::path::PathBuf {
    if crate::xtra_bundle::is_main(path) && path.is_file() {
        return path.to_path_buf();
    }
    crate::xtra_bundle::mains(path).into_iter().find(|p| p.is_file()).unwrap_or_else(|| path.to_path_buf())
}

/// The files of the mod at `path`, read now from its own files, never from a cached listing (a mod replaced since keeps
/// no old answer): the .utoc's paths as written, mount root and all, else the .pak's. Err when they cannot be read.
fn fresh_files(path: &Path) -> Result<Vec<String>, String> {
    let main = listing_file(path);
    let _reading = crate::xtra_parse_guard::reading(&main, &format!("{:?}", crate::mod_fingerprint(&main)))?;
    let utoc = crate::xtra_bundle::companion(&main, "utoc");
    let pak = main.to_str().ok_or("The mod's name cannot be read")?.to_string();
    // a reader that cannot start (its library missing) panics: that is a listing not read, never a crash of the command
    std::panic::catch_unwind(move || {
        if utoc.is_file() {
            return crate::utoc_utils::list_raw(&utoc);
        }
        uasset_toolkit::list_pak(&pak, Some(crate::install_mod::AES_KEY_HEX), None).map(|l| l.files.into_iter().map(|e| e.path).collect()).map_err(|e| e.to_string())
    })
    .unwrap_or_else(|_| Err("The mod's files could not be read".into()))
}

/// What the Mod Updater says when it cannot read a mod's files at the moment it would change them.
pub(crate) const UNSURE: &str = "The Mod Updater could not read this mod's files to make sure it is no screen shake or FOV slider mod, so it left it as it is. Try again.";

/// What the door says from a listing read now: one that cannot be read is refused, never guessed.
fn door_read(files: Result<Vec<String>, String>) -> Result<(), String> {
    files.map_or_else(|_| Err(crate::xtra_ops::refused(UNSURE)), |f| door(&f))
}

/// The door at the moment a mod's files move, go to Recently deleted, or turn off: its listing read fresh.
pub(crate) fn at_move(path: &Path) -> Result<(), String> {
    door_read(fresh_files(path))
}

/// Whether the mod at `path` is never-touch by the app's listing of it. False when it cannot be read (as today).
pub(crate) fn never_touch_at(path: &Path, state: &Arc<Mutex<AppState>>) -> bool {
    crate::compute_mod_details(&listing_file(path), state).is_ok_and(|d| never_touch(&d.files))
}

/// The ones of `mod_paths` the Mod Updater never touches: the window and the pipeline ask before anything changes.
#[tauri::command]
pub async fn xtra_vfx_never_touch(mod_paths: Vec<String>, state: tauri::State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    crate::blocking(move || Ok(mod_paths.into_iter().filter(|p| never_touch_at(Path::new(p), &state)).collect())).await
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

    #[test]
    fn an_update_from_a_protected_original_is_refused() {
        // the mod itself is ordinary, the kept original it would start from is an FOV slider
        assert!(door_from(&v(&["/Game/Marvel/VFX/MI_Glow.uasset"]), &v(&["/Game/FOV/BP_FovSettingsHandler.uasset"])).is_err());
        assert!(door_from(&v(&["/Game/Marvel/VFX/MI_Glow.uasset"]), &v(&["/Game/Marvel/VFX/MI_Glow.uasset"])).is_ok());
    }

    #[test]
    fn a_folder_under_no_mount_root_the_game_knows_is_not_the_games() {
        // a path with no game root (another project, or none) never counts as the game's FOV folder: unsure is no mark
        for f in ["../../../FOV/BP_Test.uasset", "FOV/BP_Test.uasset", "Engine/Content/FOV/BP_Test.uasset", "Other/FOV/CameraShake_X.uasset"] {
            assert!(!never_touch(&v(&[f])), "{f}");
        }
    }

    #[test]
    fn the_exact_copy_asked_about_is_the_one_read() {
        let d = tempfile::tempdir().unwrap();
        for f in ["Glow_9999999_P.pak", "Glow_9999999_P.bak_repak"] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        let off = d.path().join("Glow_9999999_P.bak_repak");
        assert_eq!(listing_file(&off), off, "the off copy itself, never the .pak beside it");
    }

    #[test]
    fn another_projects_fov_folder_is_no_mark_through_the_listing_reader() {
        // the raw paths the door reads at the move (fresh_files): the mount root stays
        assert!(!never_touch(&v(&["../../../OtherProject/Content/FOV/BP_Test.uasset"])));
        assert!(never_touch(&v(&["../../../Marvel/Content/FOV/BP_Test.uasset"])));
    }

    #[test]
    fn a_mod_whose_files_cannot_be_read_at_the_move_is_left_as_it_is() {
        // unsure at the moment of a change is no change: refused, never guessed from an older listing
        assert!(door_read(Err("unreadable".into())).is_err_and(|e| e.starts_with("[refused] ")));
        let d = tempfile::tempdir().unwrap();
        let junk = d.path().join("Junk_9999999_P.pak");
        std::fs::write(&junk, "not a pak").unwrap();
        assert!(at_move(&junk).is_err(), "a file no reader understands");
        assert!(door_read(Ok(v(&["/Game/Marvel/VFX/MI_Glow.uasset"]))).is_ok());
        assert!(door_read(Ok(v(&["../../../Marvel/Content/FOV/BP_Fov.uasset"]))).is_err_and(|e| e == refusal()));
    }

    #[test]
    fn the_mod_updater_refuses_a_never_touch_mod_at_its_door() {
        for files in [v(&["/Game/FOV/BP_FovSettingsHandler.uasset"]), v(&["/Game/Marvel/AbilitySystem/CameraShake_1.uasset", "/Game/Marvel/VFX/NS_Hit.uasset"])] {
            assert!(door(&files).is_err_and(|e| e == format!("[refused] [never] {REFUSED}")), "{files:?}");
        }
        assert!(door(&v(&["/Game/Marvel/VFX/Materials/MI_Glow.uasset"])).is_ok());
    }
}
