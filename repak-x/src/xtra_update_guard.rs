//! repakxtra: screen shake and FOV slider mods, which the Mod Updater never changes. One answer, from a mod's whole file
//! list (never the Library's shortened one, never its name), for every door: the updater's list, its badges, Update and
//! Update all, a decrypt, a turn-off, and placing a rebuilt copy. A user turning a mod on or off in the Library is not
//! the updater and is never asked.

use std::path::{Path, PathBuf};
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

/// Whether a file or package (any mount root, with or without its extension) is one of an FOV slider's own: what the
/// class check finds on it is the slider's own edit, never a crash it proves (xtra_layout mod_reason).
pub(crate) fn is_fov_package(file: &str) -> bool {
    let k = game_key(file);
    let k = if k.contains('.') { k } else { format!("{k}.uasset") };
    package_key(&k).is_some_and(|k| is_fov(&k))
}

/// Every main file of the mod at `path` that is there now (.pak, .bak_repak, .pak.bak_repak, .pak_disabled), else its
/// .utoc: what a change to the mod moves, each read on its own (an ordinary .pak can sit beside a protected off copy).
pub(crate) fn mains_of(path: &Path) -> Vec<PathBuf> {
    let mains: Vec<PathBuf> = crate::xtra_bundle::mains(path).into_iter().filter(|p| p.is_file()).collect();
    if mains.is_empty() { [crate::xtra_bundle::companion(path, "utoc")].into_iter().filter(|p| p.is_file()).collect() } else { mains }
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

/// A refusal about this one mod (it is guarded, or cannot be read now): marked refused and skip, so a batch leaves out
/// only this mod and goes on (pipeline.ts skipsMod). Any other refusal (the game open, a file held) stops the rest.
pub(crate) fn skip(msg: impl std::fmt::Display) -> String {
    crate::xtra_ops::refused(format!("[skip] {msg}"))
}

/// Every file of a mod or a copy read now, never a cached listing: its .utoc's and its main .pak's, the mount kept as the
/// container has it. None when a half that is there cannot be read, or neither is there.
pub(crate) fn listed_with(main: Option<&Path>, utoc: Option<&Path>, read_utoc: Reader, list_pak: Reader) -> Option<Vec<String>> {
    let (main, utoc) = (main.filter(|p| p.is_file()), utoc.filter(|p| p.is_file()));
    if main.is_none() && utoc.is_none() {
        return None;
    }
    let mut files = Vec::new();
    if let Some(u) = utoc {
        files.extend(read_utoc(u)?);
    }
    if let Some(m) = main {
        files.extend(list_pak(m)?);
    }
    Some(files)
}

// Each read through the crash guard (xtra_parse_guard): a mod that closed the app when it was read is unread here
fn raw_utoc(utoc: &Path) -> Option<Vec<String>> {
    let _reading = crate::xtra_parse_guard::reading(utoc, &format!("{:?}", crate::mod_fingerprint(utoc))).ok()?;
    uasset_toolkit::list_iostore_files(&utoc.to_string_lossy(), Some(crate::install_mod::AES_KEY_HEX)).ok().map(|r| r.files)
}

fn raw_pak(pak: &Path) -> Option<Vec<String>> {
    let _reading = crate::xtra_parse_guard::reading(pak, &format!("{:?}", crate::mod_fingerprint(pak))).ok()?;
    uasset_toolkit::list_pak_files(&pak.to_string_lossy(), Some(crate::install_mod::AES_KEY_HEX)).ok()
}

/// The guard of the mod at `path` from its files read now: what a door that changes, moves, encrypts, or turns off a mod
/// asks (a cached listing can outlive a same-size, same-time replacement). None when it cannot be read whole.
pub(crate) fn guard_fresh(path: &Path) -> Option<Guard> {
    // every main file on its own: guarded when one is, unknown when one cannot be read
    let mains = mains_of(path);
    if mains.is_empty() {
        return None;
    }
    let mut found = Guard::None;
    for m in mains {
        let g = guard_file_fresh(&m)?;
        if g.guarded() {
            found = g;
        }
    }
    Some(found)
}

/// The guard of one exact file of a mod read now: a main file (an on and an off copy can sit side by side, each its own
/// .pak) with the mod's .utoc, or the .utoc alone.
pub(crate) fn guard_file_fresh(file: &Path) -> Option<Guard> {
    let utoc = crate::xtra_bundle::companion(file, "utoc");
    let main = crate::xtra_bundle::is_main(file).then_some(file);
    listed_with(main, Some(&utoc), &raw_utoc, &raw_pak).map(|f| guard(&f))
}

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
pub(crate) fn refuse(path: &Path) -> Result<(), String> {
    if guard_fresh(path).is_some_and(Guard::guarded) { Err(skip(REFUSED)) } else { Ok(()) }
}

/// What the Mod Updater says when it leaves a mod alone because it could not read its files.
pub(crate) const UNREAD: &str = "The Mod Updater could not read this mod's files, so it left it as it is.";

/// Refuses (marked) a copy the updater made of a mod (a decrypted or rebuilt one, before it replaces anything) that
/// turns out to be guarded, or that cannot be read whole: the check for a mod whose own files could not be listed.
/// `utoc`: the copy's .utoc.
pub(crate) fn refuse_copy(utoc: &Path) -> Result<(), String> {
    refuse_copy_with(utoc, None)
}

/// The files of a staged update (its .utoc and the .pak beside it), read now. None when it cannot be read whole.
pub(crate) fn staged_files(utoc: &Path) -> Option<Vec<String>> {
    copy_listing(utoc, None, &raw_utoc, &raw_pak)
}

/// refuse_copy with the .pak half to read beside the copy (a decrypted copy has none of its own).
pub(crate) fn refuse_copy_with(utoc: &Path, half: Option<&Path>) -> Result<(), String> {
    let files = copy_listing(utoc, half, &raw_utoc, &raw_pak).ok_or_else(|| skip(UNREAD))?;
    refuse_files(&files)
}

/// Reads one container's file list, or None when it cannot.
pub(crate) type Reader<'a> = &'a dyn Fn(&Path) -> Option<Vec<String>>;

/// The files of a copy the updater made, with `half` the main .pak to read beside it. Old rule: the .pak beside the
/// copy's .utoc only.
pub(crate) fn copy_listing(utoc: &Path, half: Option<&Path>, read_utoc: Reader, list_pak: Reader) -> Option<Vec<String>> {
    if !utoc.is_file() {
        return None;
    }
    // a decrypted copy is a .utoc and a .ucas only: its .pak half is the installed mod's, read as it is
    let main = half.map(Path::to_path_buf).or_else(|| crate::xtra_bundle::mains(utoc).into_iter().find(|p| p.is_file()));
    listed_with(main.as_deref(), Some(utoc), read_utoc, list_pak)
}

/// Whether the Library offers this mod to the Mod Updater at all (ModDetails update_guarded): `unlisted` when its file
/// list could be read only in part.
pub(crate) fn update_blocked(files: &[String], unlisted: bool) -> bool {
    unlisted || guard(files).guarded()
}

/// Whether placing an update may go on: `source` the guard of the mod it was made from, `staged` the update's files.
pub(crate) fn placement_check(source: Option<Guard>, staged: Option<Vec<String>>) -> Result<(), String> {
    // the update's own files always: it can come from an original in Recently deleted, not the mod `source` names. And
    // the installed mod it replaces must be known: never turned off and trashed unread
    match source {
        Some(g) if g.guarded() => return Err(skip(REFUSED)),
        None => return Err(skip(UNREAD)),
        Some(_) => {}
    }
    refuse_files(&staged.ok_or_else(|| skip(UNREAD))?)
}

/// Whether the Mod Updater may turn this mod off (`on`: it is on now, `g`: its guard read now).
pub(crate) fn turn_off_check(on: bool, off_in_way: bool, g: Option<Guard>) -> Result<(), String> {
    // off already: no file changes, only the note that keeps it off
    if !on {
        return Ok(());
    }
    // never over another copy, whatever the Library's overwrite setting: the off name is taken
    if off_in_way {
        return Err(skip("An off copy of this mod is already in the mods folder, so the Mod Updater left it on."));
    }
    match g {
        Some(g) if !g.guarded() => Ok(()),
        Some(_) => Err(skip(REFUSED)),
        None => Err(skip(UNREAD)),
    }
}

pub(crate) fn refuse_files(files: &[String]) -> Result<(), String> {
    if guard(files).guarded() { Err(skip(REFUSED)) } else { Ok(()) }
}

/// The Mod Updater window, before a mod chosen with Add .utoc or sent from the Library becomes a row: the ones of
/// `mod_paths` it never changes, and the ones it cannot read now, each read fresh.
#[tauri::command]
pub async fn xtra_vfx_guarded(mod_paths: Vec<String>) -> Result<Vec<Blocked>, String> {
    crate::blocking(move || Ok(mod_paths.into_iter().filter_map(|p| match guard_fresh(Path::new(&p)) {
        Some(g) if !g.guarded() => None,
        g => Some(Blocked { path: p, unread: g.is_none() }),
    }).collect())).await
}

/// A mod the Mod Updater window never makes a row for: a screen shake or FOV slider mod, or (`unread`) one whose files
/// cannot be read now, so it is not known to be neither.
#[derive(serde::Serialize)]
pub struct Blocked {
    path: String,
    unread: bool,
}

/// The sentence a crash warning ends with on a mod whose files cannot be read now, in place of an update.
pub(crate) const UNREAD_TURN_OFF: &str = "The Mod Updater could not read its files now, so turn it off or get a newer version from its author.";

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
    fn a_decrypted_copy_is_checked_with_the_installed_pak_half() {
        let d = tempfile::tempdir().unwrap();
        // the decrypted copy is a .utoc and a .ucas only: its .pak half is the installed mod's
        let copy = d.path().join("copy").join("Glow_9999999_P.utoc");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, "toc").unwrap();
        let main = d.path().join("Glow_9999999_P.pak");
        std::fs::write(&main, "pak").unwrap();
        let utoc = |_: &Path| Some(v(&["../../../Marvel/Content/Marvel/VFX/Materials/MI_Glow.uasset"]));
        let fov = |_: &Path| Some(v(&["Marvel/Content/FOV/BP_FovSettingsHandler.uasset"]));
        let unread = |_: &Path| None;
        assert_eq!(copy_listing(&copy, Some(&main), &utoc, &fov).map(|f| guard(&f)), Some(Guard::Mixed), "an FOV slider in the .pak half");
        assert_eq!(copy_listing(&copy, Some(&main), &utoc, &unread), None, "a .pak half that cannot be read");
    }

    #[test]
    fn the_update_itself_is_always_checked_before_it_is_placed() {
        // made from a mod known to be ordinary (an archived original can stand in for it): the update's own files decide
        assert!(placement_check(Some(Guard::None), Some(v(&["Marvel/Content/FOV/BP_Fov.uasset", "Marvel/Content/Marvel/VFX/MI_Glow.uasset"]))).is_err(), "a guarded update");
        assert!(placement_check(Some(Guard::None), None).is_err(), "an update that cannot be read");
        assert!(placement_check(Some(Guard::None), Some(v(&["Marvel/Content/Marvel/VFX/MI_Glow.uasset"]))).is_ok());
        assert!(placement_check(Some(Guard::Whole), Some(v(&["Marvel/Content/Marvel/VFX/MI_Glow.uasset"]))).is_err(), "a guarded source");
    }

    #[test]
    fn an_off_mod_the_updater_cannot_read_still_gets_its_safety_record() {
        // already off: nothing of it changes, only the note that keeps it off (xtra_safe_off.rs)
        assert!(turn_off_check(false, false, None).is_ok());
        assert!(turn_off_check(false, false, Some(Guard::Whole)).is_ok());
        // on: never turned off by the updater unless it is known to be ordinary
        assert!(turn_off_check(true, false, None).is_err() && turn_off_check(true, false, Some(Guard::Mixed)).is_err() && turn_off_check(true, false, Some(Guard::None)).is_ok());
    }

    #[test]
    fn a_mod_the_updater_never_changes_is_refused_as_that_mod_only() {
        // a typed refusal: the batch goes on without it (pipeline.ts skipsMod), any other refusal stops the rest
        for e in [refuse_files(&v(&["Marvel/Content/FOV/BP_Fov.uasset"])).unwrap_err(), placement_check(Some(Guard::None), None).unwrap_err(), turn_off_check(true, false, None).unwrap_err()] {
            assert!(e.starts_with("[refused] [skip] "), "{e}");
        }
    }

    #[test]
    fn a_mod_whose_list_is_read_in_part_is_not_offered_to_the_updater() {
        let plain = v(&["Marvel/Content/Marvel/VFX/Materials/MI_Glow.uasset"]);
        assert!(update_blocked(&plain, true), "half read: unknown, not eligible");
        assert!(!update_blocked(&plain, false));
        assert!(update_blocked(&v(&["/Game/FOV/BP_Fov.uasset"]), false));
    }

    #[test]
    fn the_updaters_turn_off_never_overwrites_an_off_copy() {
        // an off copy in the way (a protected one, say): left on, as this mod only, whatever the Library's overwrite setting
        assert!(turn_off_check(true, true, Some(Guard::None)).is_err_and(|e| e.starts_with("[refused] [skip] ")));
        assert!(turn_off_check(true, false, Some(Guard::None)).is_ok());
    }

    #[test]
    fn an_update_from_a_source_that_cannot_be_read_now_is_refused() {
        // made from an archived original: the installed mod it replaces must be known, never turned off and trashed unread
        assert!(placement_check(None, Some(v(&["Marvel/Content/Marvel/VFX/MI_Glow.uasset"]))).is_err());
    }

    #[test]
    fn the_listing_reader_keeps_its_old_mapping_and_never_panics() {
        let norm = crate::utoc_utils::normalize_iostore_path;
        // its other readers (file tables, the type sort, relink hashes) keep what they had: plugin content as before
        assert_eq!(norm("../../../Marvel/Plugins/MarvelGAS/Content/Abilities/GA_X.uasset"), "/Game/Abilities/GA_X.uasset");
        assert_eq!(norm("../../../Marvel/Content/FOV/BP_Test.uasset"), "/Game/FOV/BP_Test.uasset");
        // a root with a letter of two bytes where the cut would fall
        let _ = norm("../../../12345678901234\u{e9}/Content/FOV/BP_Test.uasset");
        let _ = norm("../../../1234567890123\u{e9}/Content/FOV/BP_Test.uasset");
        // the guard reads raw listings (guard_fresh): another project's FOV folder is not the game's
        assert_eq!(guard(&v(&["../../../OtherProject/Content/FOV/BP_Test.uasset"])), Guard::None);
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
