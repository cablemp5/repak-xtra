//! repakxtra: screen shake and FOV slider mods, which the Mod Updater never changes. One answer, from a mod's whole file
//! list (never the Library's shortened one, never its name), for every door: the updater's list, its badges, Update and
//! Update all, a decrypt, a turn-off, and placing a rebuilt copy. A user turning a mod on or off in the Library is not
//! the updater and is never asked.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::AppState;

/// What a mod's files say about the Mod Updater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Guard {
    /// no screen shake or FOV slider asset: the updater may work on it
    None,
    /// an FOV slider's assets beside other game assets (a bundle): never changed, since rebuilding it can break the
    /// slider. A crash its files prove reads as "turn it off". A camera shake beside other assets is no screen shake mod
    Mixed,
    /// nothing but camera shakes (with the ability montages a no-shake mod zeroes) and FOV slider assets
    Whole,
}

impl Guard {
    pub(crate) fn guarded(self) -> bool {
        self != Guard::None
    }
}

/// The game's own mount roots: their Content folder is the game's (/Game/ in an IoStore listing).
const GAME_ROOTS: &[&str] = &["marvel", "marvel_new"];

/// A file as the game knows it, lowercase, from its mount root on: "Marvel/Content/FOV/X.uasset" (a .pak's),
/// "Marvel_New/Content/...", "/Game/FOV/X.uasset" (an IoStore mod's, utoc_utils normalize_iostore_path) and
/// "../../../Marvel/Content/..." all become "fov/x.uasset". Only the game's own roots count, and only their own Content
/// folder, so another project's Content, or a folder named Content or FOV deeper in a mod's own tree, is never the game's.
fn game_key(file: &str) -> String {
    let k = file.replace('\\', "/").to_ascii_lowercase();
    let segs: Vec<&str> = k.split('/').filter(|s| !s.is_empty() && *s != "." && *s != "..").collect();
    match segs.as_slice() {
        ["game", rest @ ..] => rest.join("/"),
        [root, "content", rest @ ..] if GAME_ROOTS.contains(root) => rest.join("/"),
        all => all.join("/"),
    }
}

/// The package a file belongs to, by its .uasset: a mod can ship only a package's .uexp or .ubulk half, which is the
/// same asset to the game. None for a file that is no package.
#[allow(clippy::case_sensitive_file_extension_comparisons)] // `key` is a game_key, lowercased already
fn package_key(key: &str) -> Option<String> {
    if key.ends_with(".uasset") || key.ends_with(".umap") {
        return Some(key.to_string());
    }
    [".uexp", ".ubulk", ".uptnl"].iter().find_map(|x| key.strip_suffix(x)).map(|stem| format!("{stem}.uasset"))
}

#[allow(clippy::case_sensitive_file_extension_comparisons)] // `key` is a game_key, lowercased already
fn is_asset(key: &str) -> bool {
    key.ends_with(".uasset") || key.ends_with(".umap")
}

/// A camera shake of the game, as xtra_safety.rs is_shake finds them (CameraShake_*, 2206CameraShakeClass, camera_shake,
/// and CS_ files in a CameraShake folder), but never a recoil one: a recoil mod is no screen shake mod. Not a picture,
/// material, model, or effect whose name holds the word.
fn is_shake(key: &str) -> bool {
    let (folder, name) = key.rsplit_once('/').unwrap_or(("", key));
    if !name.ends_with(".uasset") || name.contains("recoil") || ["t_", "m_", "mi_", "mf_", "sk_", "sm_", "ns_", "ne_"].iter().any(|p| name.starts_with(p)) {
        return false;
    }
    ["camerashake", "camera_shake"].iter().any(|w| name.contains(w))
        || (folder.split('/').any(|f| f == "camerashake") && (name.starts_with("cs_") || name.contains("_cs_")))
}

/// An FOV slider's own Blueprints: the game's FOV folder at the root of its content, nothing deeper.
fn is_fov(key: &str) -> bool {
    key.starts_with("fov/") && is_asset(key)
}

/// An ability montage, whose camera curves a no-shake mod zeroes beside its camera shakes.
fn is_montage(key: &str) -> bool {
    let name = key.rsplit('/').next().unwrap_or(key);
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    stem.ends_with("_mt") || stem.ends_with("_montage")
}

/// What a mod's files (its whole list, any mount root) say about the Mod Updater. Pure. A screen shake mod is nothing but
/// camera shakes (and montages): one camera shake in a skin's effects leaves it an ordinary mod. An FOV slider guards
/// any mod it is in.
pub(crate) fn guard(files: &[String]) -> Guard {
    let mut keys: Vec<String> = files.iter().filter_map(|f| package_key(&game_key(f))).collect();
    keys.sort();
    keys.dedup();
    let (shake, fov) = (keys.iter().any(|k| is_shake(k)), keys.iter().any(|k| is_fov(k)));
    if !shake && !fov {
        Guard::None
    } else if keys.iter().all(|k| is_shake(k) || is_fov(k) || is_montage(k)) {
        Guard::Whole
    } else if fov {
        Guard::Mixed
    } else {
        Guard::None
    }
}

/// The said refusal, marked as one (xtra_ops refused: pipeline.ts counts no failure and keeps nothing).
pub(crate) const REFUSED: &str = "The Mod Updater never changes a screen shake or FOV slider mod.";

/// The guard of the mod at `path` (its .pak, .bak_repak or .utoc) from its whole file list, or None when that list
/// cannot be read now (then nothing is known, and the caller checks the copy it made before it replaces anything).
pub(crate) fn guard_of(path: &Path, state: &Arc<Mutex<AppState>>) -> Option<Guard> {
    let main = crate::xtra_bundle::mains(path).into_iter().find(|p| p.is_file());
    if let Some(main) = main {
        let d = crate::compute_mod_details(&main, state).ok()?;
        let g = guard(&d.files);
        // half of it unread: what was read can prove a guard, never its absence
        return (g.guarded() || !d.unlisted).then_some(g);
    }
    // a .utoc chosen by itself (Add .utoc), with no .pak beside it
    let utoc = crate::xtra_bundle::companion(path, "utoc");
    let files: Vec<String> = crate::utoc_utils::try_read_utoc(&utoc).ok()?.into_iter().map(|e| e.file_path).collect();
    Some(guard(&files))
}

/// Refuses (marked) a guarded mod. One whose files cannot be read passes here: the caller checks its own copy.
pub(crate) fn refuse(path: &Path, state: &Arc<Mutex<AppState>>) -> Result<(), String> {
    if guard_of(path, state).is_some_and(Guard::guarded) { Err(crate::xtra_ops::refused(REFUSED)) } else { Ok(()) }
}

/// What the Mod Updater says when it leaves a mod alone because it could not read its files.
pub(crate) const UNREAD: &str = "The Mod Updater could not read this mod's files, so it left it as it is.";

/// Refuses (marked) a guarded mod, and one whose files cannot be read now: for a change with no copy to check first (the
/// Mod Updater turning a mod off). A user turning a mod off in the Library never asks.
pub(crate) fn refuse_unknown(path: &Path, state: &Arc<Mutex<AppState>>) -> Result<(), String> {
    match guard_of(path, state) {
        Some(g) if !g.guarded() => Ok(()),
        Some(_) => Err(crate::xtra_ops::refused(REFUSED)),
        None => Err(crate::xtra_ops::refused(UNREAD)),
    }
}

/// Refuses (marked) a copy the updater made of a mod (a decrypted or rebuilt one, before it replaces anything) that
/// turns out to be guarded, or that cannot be read whole: the check for a mod whose own files could not be listed.
/// `utoc`: the copy's .utoc.
pub(crate) fn refuse_copy(utoc: &Path) -> Result<(), String> {
    let files = copy_files(utoc).ok_or_else(|| crate::xtra_ops::refused(UNREAD))?;
    refuse_files(&files)
}

/// Every file of a copy: its .utoc's, and its .pak half's when it has one (a hybrid can keep a guarded asset there). None
/// when either half cannot be read.
fn copy_files(utoc: &Path) -> Option<Vec<String>> {
    if !utoc.is_file() {
        return None;
    }
    let mut files: Vec<String> = crate::utoc_utils::try_read_utoc(utoc).ok()?.into_iter().map(|e| e.file_path).collect();
    if let Some(pak) = crate::xtra_bundle::mains(utoc).into_iter().find(|p| p.is_file()) {
        files.extend(uasset_toolkit::list_pak_files(&pak.to_string_lossy(), Some(crate::install_mod::AES_KEY_HEX)).ok()?);
    }
    Some(files)
}

pub(crate) fn refuse_files(files: &[String]) -> Result<(), String> {
    if guard(files).guarded() { Err(crate::xtra_ops::refused(REFUSED)) } else { Ok(()) }
}

/// The Mod Updater window, before a mod chosen with Add .utoc or sent from the Library becomes a row: the ones of
/// `mod_paths` it never changes. One that cannot be read now is not among them (every change asks again, refuse).
#[tauri::command]
pub async fn xtra_vfx_guarded(mod_paths: Vec<String>, state: tauri::State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    crate::blocking(move || Ok(mod_paths.into_iter().filter(|p| guard_of(Path::new(p), &state).is_some_and(Guard::guarded)).collect())).await
}

/// The sentence a guarded mod's warning ends with, in place of what the Mod Updater would do.
pub(crate) const TURN_OFF: &str = "The Mod Updater never changes screen shake or FOV slider mods, so turn it off or get a newer version from its author.";

/// A reason without what the Mod Updater would do: its sentences that name it, and the mappings notes it adds (the
/// saved mappings, a wait for new ones). Empty when nothing else is left.
pub(crate) fn without_updater(reason: &str) -> String {
    const STATE: &[&str] = &["It waits for the mappings", "No patch newer than the saved game mappings", "An update found it needs the game's new mappings"];
    reason
        .split_inclusive(". ")
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("Mod Updater") && !STATE.iter().any(|p| s.starts_with(p)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(f: &[&str]) -> Vec<String> {
        f.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_shake_or_fov_mod_is_known_by_its_assets_in_both_path_forms() {
        // a screen shake mod: camera shakes, with or without the ability montages, named anything
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/AbilitySystem/1039/103912/CameraShake_103912_Hit03.uasset", "Marvel/Content/Marvel/AbilitySystem/1039/103912/CameraShake_103912_Hit03.uexp"])), Guard::Whole);
        assert_eq!(guard(&v(&["Marvel\\Content\\Marvel\\AbilitySystem\\1027\\102761\\Camerashake_102761.uasset", "Marvel/Content/Marvel/Characters/1045/1045001/Animations/104531_01_MT.uasset"])), Guard::Whole);
        // the other camera shake names xtra_safety.rs knows
        assert_eq!(guard(&v(&["/Game/Marvel/Data/2206CameraShakeClass.uasset"])), Guard::Whole);
        assert_eq!(guard(&v(&["/Game/Marvel/Camera/Hit_Camera_Shake_01.uasset"])), Guard::Whole);
        assert_eq!(guard(&v(&["/Game/Marvel/AbilitySystem/CameraShake/CS_Hit.uasset", "/Game/Marvel/AbilitySystem/CameraShake/1045_CS_Ult.uasset"])), Guard::Whole);
        // an FOV slider, as a .pak lists it, as Marvel_New does, and as an IoStore mod does
        for root in ["Marvel/Content/FOV/", "Marvel_New/Content/FOV/", "/Game/FOV/", "../../../Marvel/Content/FOV/"] {
            assert_eq!(guard(&v(&[&format!("{root}BP_FovSettingsHandler.uasset")])), Guard::Whole, "{root}");
        }
        // beside the game tables it edits: a bundle, guarded as a whole
        assert_eq!(guard(&v(&["/Game/FOV/BP_FovSettingsHandler.uasset", "/Game/Marvel/Data/DataTable/UI/Setting/SettingPageLayout/SettingPageLayoutTable.uasset"])), Guard::Mixed);
        // a mesh with an FOV slider: guarded too, but mixed
        assert_eq!(guard(&v(&["/Game/Marvel/Characters/1045/Meshes/SK_1045.uasset", "/Game/FOV/BP_Fov.uasset"])), Guard::Mixed);
        // only the halves a package can ship without its .uasset: still the same asset
        assert_eq!(guard(&v(&["Marvel/Content/FOV/BP_FovSettingsHandler.uexp"])), Guard::Whole, "an FOV slider's .uexp alone");
        assert_eq!(guard(&v(&["/Game/Marvel/AbilitySystem/1039/CameraShake_103912.uexp", "/Game/Marvel/AbilitySystem/1039/CameraShake_103912.ubulk"])), Guard::Whole, "a camera shake's .uexp and .ubulk");
        // a Blueprint named for camera shake (an options Blueprint): unsure, so guarded. The Mod Updater never changes it
        // and it gets no Needs update, never a badge it may not deserve
        assert_eq!(guard(&v(&["/Game/Marvel/Settings/BP_CameraShakeOptions.uasset"])), Guard::Whole);
    }

    #[test]
    fn a_vfx_mod_with_one_camera_shake_is_still_updated() {
        // a skin's effects that also ship their ability's camera shake: no screen shake mod, so listed and updated as before
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/AbilitySystem/1039/CameraShake_103912_Hit03.uasset", "Marvel/Content/Marvel/VFX/Particles/NS_Hit.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["/Game/Marvel/AbilitySystem/CameraShake/CS_Hit.uasset", "/Game/Marvel/VFX/Materials/MI_Glow.uasset", "/Game/Marvel/VFX/Particles/NS_Glow.uasset"])), Guard::None);
    }

    #[test]
    fn only_the_games_own_mount_roots_count() {
        assert_eq!(guard(&v(&["OtherProject/Content/FOV/BP_Test.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["../../../OtherProject/Content/FOV/BP_Test.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["Engine/Content/FOV/BP_Test.uasset"])), Guard::None);
    }

    #[test]
    fn a_copy_that_cannot_be_read_is_refused() {
        let d = tempfile::tempdir().unwrap();
        // no .utoc to read, by itself or beside its .pak half: nothing is known, so nothing is placed. (A .utoc the
        // container tool cannot read takes the same path: it needs the native tool, which these tests run without)
        let missing = d.path().join("Gone_9999999_P.utoc");
        assert!(refuse_copy(&missing).is_err_and(|e| e.starts_with("[refused]")), "a missing .utoc");
        std::fs::write(d.path().join("Half_9999999_P.pak"), "pak").unwrap();
        assert!(refuse_copy(&d.path().join("Half_9999999_P.utoc")).is_err_and(|e| e.starts_with("[refused]")), "a .pak whose .utoc is gone");
    }

    #[test]
    fn a_name_or_a_lookalike_folder_is_never_a_guard() {
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/VFX/Materials/MI_NoShake_Glow.uasset"])), Guard::None, "its name only");
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/VFX/noshake_glow/MI_Glow.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/Characters/1045/1045001/Animations/104531_01_MT.uasset"])), Guard::None, "a montage alone");
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/UI/FOVIcon/T_Fov.uasset"])), Guard::None);
        // a folder named FOV or Content deeper in the tree is not the game's
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/UI/FOV/WBP_Fov.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["/Game/Marvel/Mods/Content/FOV/BP_Fov.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["Marvel/Content/Marvel/Content/FOV/BP_Fov.uasset"])), Guard::None);
        // recoil, and a texture or material named for camera shake
        assert_eq!(guard(&v(&["/Game/Marvel/Weapons/CameraShake_Recoil_1045.uasset"])), Guard::None);
        assert_eq!(guard(&v(&["/Game/Marvel/UI/T_CameraShake_Icon.uasset", "/Game/Marvel/UI/MI_CameraShake.uasset"])), Guard::None);
        // the FOV folder's own data only, never a sound bank or a loose file there
        assert_eq!(guard(&v(&["/Game/FOV/readme.txt"])), Guard::None);
        assert_eq!(guard(&[]), Guard::None);
    }

    #[test]
    fn a_reason_without_the_updater_keeps_what_is_wrong() {
        let r = "A game update moved a game class that 2 of its files use, so the game cannot load them. The Mod Updater points them at the class's new place. It waits for the mappings of game build 7: the update changed 3 of the files it rebuilds.";
        assert_eq!(without_updater(r), "A game update moved a game class that 2 of its files use, so the game cannot load them.");
        assert_eq!(without_updater("An update found it needs the game's new mappings before it can be rebuilt whole."), "");
        // a sentence that names mappings for another reason stays
        let n = "Its Niagara effects are in the layout of an older game build, whatever the file's date says (an earlier update made with old game mappings, or an old mod installed again). The game can crash on them. The Mod Updater rebuilds them on the new game files.";
        assert!(without_updater(n).ends_with("installed again). The game can crash on them."));
    }
}
