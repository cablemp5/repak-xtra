//! repakxtra: shortcut: the ban risk check reads names only, so a renamed Blueprint or a mesh swap is missed, compare VFX and mesh sizes if needed

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::State;

/// The files Marvel Rivals' notice names as anti-cheat triggers.
const BANNED: &[&str] = &["pystubber.asi", "marvelrivalsunmountblocker.asi"];

#[derive(Serialize, Debug, PartialEq)]
pub struct Plugin {
    name: String,
    /// relative to Binaries\Win64
    place: String,
    /// "banned", "unknown" or "bundled"
    kind: &'static str,
}

/// The mods check: what it flagged, and the mods it could not read (never counted as clean).
#[derive(Serialize, Debug)]
pub struct Scan {
    risks: Vec<Risk>,
    unread: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Risk {
    path: String,
    /// a few words for the list ("Removes screen shake")
    short: String,
    reason: String,
}

/// A folder that is not there holds no plugins. One that cannot be read is an error, never an empty (clean) list.
fn plugins_in(win64: &Path) -> Result<Vec<Plugin>, String> {
    let mut out = Vec::new();
    for sub in ["", "plugins", "scripts"] {
        let list = match fs::read_dir(win64.join(sub)) {
            Ok(list) => list,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Could not read {}: {e}", win64.join(sub).display())),
        };
        for e in list {
            let e = e.map_err(|e| format!("Could not read {}: {e}", win64.join(sub).display()))?;
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            let proxy = sub.is_empty() && lower.strip_suffix(".dll").is_some_and(|s| crate::xtra_crash::PROXY_DLLS.contains(&s));
            if !e.path().is_file() || !(lower.ends_with(".asi") || proxy) {
                continue;
            }
            let kind = if BANNED.contains(&lower.as_str()) { "banned" }
                else if crate::xtra_setup::is_bundled_bypass(&e.path()) { "bundled" }
                else { "unknown" };
            out.push(Plugin { name, place: sub.to_string(), kind });
        }
    }
    Ok(out)
}

/// A name's words, lowercase: "NoBulletHoles_v2" is no, bullet, holes, v, 2.
fn words(name: &str) -> Vec<String> {
    let c: Vec<char> = name.chars().collect();
    let mut out = vec![String::new()];
    for (i, &ch) in c.iter().enumerate() {
        let before = i.checked_sub(1).map(|p| c[p]);
        let next = c.get(i + 1);
        // "NO" at the start of a word is one, whatever follows ("NOrecoil")
        let no = |at: usize| c.get(at) == Some(&'N') && c.get(at + 1) == Some(&'O') && !at.checked_sub(1).is_some_and(|p| c[p].is_alphabetic()) && c.get(at + 2).is_some_and(|n| n.is_lowercase());
        let inside = i > 0 && no(i - 1);
        // a capital starts a word after a small letter ("NoRecoil"), and before one after another capital ("NORecoil")
        let starts = !inside && ch.is_uppercase() && before.is_some_and(|b| b.is_lowercase() || (b.is_uppercase() && next.is_some_and(|n| n.is_lowercase())));
        if !ch.is_alphanumeric() || starts || (i > 1 && no(i - 2)) || before.is_some_and(|b| b.is_numeric() != ch.is_numeric()) {
            out.push(String::new());
        }
        if ch.is_alphanumeric() {
            out.last_mut().expect("never empty").extend(ch.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// whole words only, so 'No Trace Recolor' is not 'no tracer' and 'Techno Impact' removes nothing
fn says(words: &[String], phrase: &[&str]) -> bool {
    const MORE: &[&str] = &["", "s", "hole", "holes", "mark", "marks", "flash", "flashes", "sound", "sounds", "fire", "frame", "frames", "effect", "effects", "fx", "vfx", "sfx", "mod", "tracer", "tracers", "trail", "trails", "impact", "impacts", "decal", "decals"];
    let whole = phrase.concat();
    let ends: Vec<usize> = phrase.iter().scan(0, |at, w| { *at += w.len(); Some(*at) }).collect();
    (0..words.len()).any(|i| {
        let mut said = String::new();
        words[i..].iter().zip(i + 1..).any(|(w, next)| {
            // a word of the name ends where one of the phrase does, or it is another word
            let fits = said.is_empty() || ends.contains(&said.len());
            said += w;
            // "norecoilv2" is the words norecoilv and 2
            let version = || words.get(next).is_some_and(|n| n.starts_with(|c: char| c.is_numeric()));
            fits && said.strip_prefix(whole.as_str()).is_some_and(|rest| MORE.contains(&rest) || rest.strip_suffix('v').is_some_and(|r| MORE.contains(&r) && version()))
        })
    })
}

/// a mod whose name says what the notice bans counts, whatever its files are called
fn by_name(path: &Path) -> Option<(String, String)> {
    let words = words(&path.file_stem()?.to_string_lossy());
    const REMOVES: &[(&[&str], &str)] = &[
        (&["no", "screen", "shake"], "screen shake"), (&["no", "camera", "shake"], "screen shake"), (&["no", "shake"], "screen shake"), (&["no", "recoil"], "weapon recoil"),
        (&["no", "impact"], "impact effects"), (&["no", "bullet"], "bullet effects"), (&["no", "tracer"], "bullet tracers"),
        (&["no", "muzzle"], "muzzle flashes"), (&["no", "footstep"], "footstep sounds"),
    ];
    REMOVES.iter().find(|(phrase, _)| says(&words, phrase)).map(|(_, what)| (format!("Removes {what}"), format!("Its name says it removes {what}.")))
}

/// a game camera shake or recoil file, by its own name or a CS_ file in a CameraShake folder; never a folder, picture, material, model or effect
fn is_shake(k: &str) -> bool {
    let (folder, name) = k.rsplit_once('/').unwrap_or(("", k));
    if !name.ends_with(".uasset") || ["t_", "m_", "mi_", "mf_", "sk_", "sm_", "ns_", "ne_"].iter().any(|p| name.starts_with(p)) {
        return false;
    }
    ["camerashake", "camera_shake", "recoil"].iter().any(|w| name.contains(w))
        || (folder.split('/').any(|f| f == "camerashake") && (name.starts_with("cs_") || name.contains("_cs_")))
}

/// only maps that are played sit in these folders; lobbies, MVP, shop and battle pass scenes are left out
fn is_played_map(k: &str) -> bool {
    const SCENES: &[&str] = &[
        "marvel/environment/lobby/", "marvel/environment/multilobby/", "marvel/environment/mvp/", "marvel/environment/showitem/",
        "marvel/maps/lobby/", "marvel/maps/multilobby/", "marvel/maps/teamlobby/", "marvel/maps/mvp/", "marvel/maps/battlepass/",
    ];
    crate::xtra_broken::is_package(k) && !SCENES.iter().any(|s| k.starts_with(s)) && ["marvel/environment/", "marvel/maps/", "marvel/levels/"].iter().any(|d| k.starts_with(d))
}

/// What a mod's files say about it, the first rule that matches. `files` as the mod lists them, any mount root.
fn judge(files: &[String]) -> Option<(String, String)> {
    // "Marvel/Content/Marvel/X.uasset" (PAK) and "/Game/Marvel/X.uasset" (IoStore) both become "marvel/x.uasset"
    let keys: Vec<String> = files.iter().map(|f| {
        let k = f.replace('\\', "/").to_lowercase();
        k.split_once("/content/").map(|(_, r)| r.to_string()).or_else(|| k.strip_prefix("/game/").map(str::to_string)).unwrap_or(k)
    }).collect();
    let name = |k: &str| k.rsplit('/').next().unwrap_or(k).to_string();
    let find = |test: &dyn Fn(&str) -> bool| keys.iter().find(|k| test(k)).map(|k| name(k));
    let has = |k: &str, words: &[&str]| words.iter().any(|w| name(k).contains(w));
    let audio = |k: &str| k.contains("wwiseaudio/");
    // shared sound banks are not flagged: most sound mods touch them, so the flag was noise
    let rules: [(&str, &str, &dyn Fn(&str) -> bool); 3] = [
        ("Changes camera shake or recoil", "Changes camera shake or weapon recoil", &is_shake),
        ("Changes footstep sounds", "Changes footstep or movement sounds, which can make enemies easier to hear", &|k| audio(k) && has(k, &["footstep", "foot_step", "foley"])),
        ("Changes maps", "Changes maps or their models and textures, which can change what players see", &is_played_map),
    ];
    rules.iter().find_map(|(short, why, test)| find(*test).map(|file| (short.to_string(), format!("{why} ({file})."))))
}

fn mods_dir(state: &State<'_, Arc<Mutex<crate::AppState>>>) -> PathBuf {
    state.lock().unwrap().game_path.clone()
}

#[tauri::command]
pub async fn xtra_safety_plugins(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Plugin>, String> {
    let Some(win64) = crate::xtra_setup::win64_dir(&mods_dir(&state)) else { return Ok(Vec::new()) };
    tauri::async_runtime::spawn_blocking(move || plugins_in(&win64)).await.map_err(|e| e.to_string())?
}

/// moves a listed plugin (never the bundled bypass) to a quarantine folder, never deletes it, then scans again to confirm it is gone
#[tauri::command]
pub async fn xtra_safety_remove_plugin(name: String, place: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Plugin>, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?;
    if crate::xtra_lock::game_open() {
        return Err("Marvel Rivals is running. Close it first.".into());
    }
    let win64 = crate::xtra_setup::win64_dir(&mods_dir(&state)).ok_or("Set the game mods path in Settings first")?;
    // only a file the scan lists right now: the name and place never reach outside Win64
    let listed = plugins_in(&win64)?;
    if !listed.iter().any(|p| p.name == name && p.place == place && p.kind != "bundled") {
        return Err(format!("{name} is not there any more."));
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
    let to = crate::app_dir().join("removed-plugins").join(secs.to_string()).join(&place);
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let from = win64.join(&place).join(&name);
    // a rename across drives fails: copy, then remove
    if fs::rename(&from, to.join(&name)).is_err() {
        fs::copy(&from, to.join(&name)).and_then(|_| fs::remove_file(&from)).map_err(|e| format!("Could not remove {name}: {e}"))?;
    }
    // repakxtra: a removal is reported only after a rescan confirms it; if the rescan fails, the moved file is gone, so the list without it stands
    let left = plugins_in(&win64).unwrap_or_else(|e| {
        crate::ui_log::warn("Ban risk", format!("Could not scan the plugins again: {e}"));
        listed.into_iter().filter(|p| !(p.name == name && p.place == place)).collect()
    });
    if left.iter().any(|p| p.name.eq_ignore_ascii_case(&name) && p.place == place) {
        return Err(format!("{name} is still beside the game after the move. Another program may have put it back."));
    }
    Ok(left)
}

/// An answer is of the files as the list saw them (each mod's files_stamp): of a mod replaced since then nothing is told. A name's answer is of any files.
fn as_listed(mut scan: Scan, listed: &[(String, String)]) -> Scan {
    let mut parts = crate::xtra_broken::Parts::default();
    for (p, stamp) in listed {
        let path = Path::new(p);
        if stamp.is_empty() || by_name(path).is_some() || crate::xtra_setup::is_managed_loader(path) || crate::xtra_broken::notice_stamp_in(path, "", &mut parts) == *stamp {
            continue;
        }
        scan.risks.retain(|r| r.path != *p);
        if !scan.unread.contains(p) {
            scan.unread.push(p.clone());
        }
    }
    scan
}

#[tauri::command]
pub async fn xtra_safety_mods(mod_paths: Vec<String>, stamps: Vec<String>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Scan, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let unread = std::cell::RefCell::new(Vec::new());
        let listed: Vec<_> = mod_paths.iter().cloned().zip(stamps).collect();
        let risks = mod_paths.into_iter().filter_map(|p| {
            let path = PathBuf::from(&p);
            // built-ins too: No Screen Shake, No Bullet Holes, and No Impact are what the notice bans
            if crate::xtra_setup::is_managed_loader(&path) {
                return None;
            }
            // a built-in says so: the player did not install it by hand, so the reason says where it came from and what to do
            let made_here = |reason: String| if crate::xtra_builtins::is_own(&path) {
                format!("{reason} repakxtra made it as a built-in, and the notice still counts it. Turn it off before you play online.")
            } else if crate::xtra_builtins::in_folder(&path) {
                format!("{reason} Another app made it as a built-in, and the notice still counts it. Turn it off before you play online.")
            } else { reason };
            if let Some((short, reason)) = by_name(&path) {
                return Some(Risk { path: p, short, reason: made_here(reason) });
            }
            let details = match crate::compute_mod_details(&path, &state) {
                Ok(d) => d,
                Err(_) => { unread.borrow_mut().push(p); return None }
            };
            let risk = judge(&details.files).map(|(short, reason)| Risk { path: p.clone(), short, reason: made_here(reason) });
            if risk.is_none() && details.unlisted {
                unread.borrow_mut().push(p); // half of its list is not there: nothing found clears nothing
            }
            risk
        }).collect();
        as_listed(Scan { risks, unread: unread.into_inner() }, &listed)
    }).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(files: &[&str]) -> bool {
        judge(&files.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_some()
    }

    #[test]
    fn a_mod_replaced_since_it_was_listed_gets_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let made = |name: &str| {
            let p = dir.path().join(format!("{name}_9999999_P.pak"));
            fs::write(&p, "a").unwrap();
            (p.to_string_lossy().into_owned(), crate::xtra_broken::notice_stamp(&p, ""))
        };
        let listed = [made("Same"), made("Risky"), made("Clean"), made("NoRecoil")];
        listed[1..].iter().for_each(|(p, _)| fs::write(p, "another file").unwrap());
        let risk = |i: usize| Risk { path: listed[i].0.clone(), short: String::new(), reason: String::new() };
        let scan = as_listed(Scan { risks: vec![risk(0), risk(1), risk(3)], unread: Vec::new() }, &listed);
        assert_eq!(scan.risks, [risk(0), risk(3)], "what its name says holds for any files");
        assert_eq!(scan.unread, [listed[1].0.clone(), listed[2].0.clone()], "neither risky nor clean");
    }

    #[test]
    fn the_rules() {
        assert!(!j(&["Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset"]), "a skin is fine");
        assert!(!j(&["Marvel/Content/WwiseAudio/bnk_sfx_1026001.bnk"]), "a hero's own sound bank is fine");
        assert!(j(&["/Game/Marvel/Camera/CameraShake/CS_Fire.uasset"]));
        assert!(j(&["Marvel/Content/Marvel/Environment/Tokyo/T_Wall.uasset"]));
        assert!(j(&["Marvel/Content/WwiseAudio/bnk_footstep_common.bnk"]));
        assert!(!j(&["Marvel/Content/WwiseAudio/bnk_sfx_common.bnk"]), "a shared sound bank is not flagged");
        assert!(!j(&["/Game/Marvel/VFX/Particles/Hero/1026/NS_1026_Hit.uasset", "/Game/Marvel/VFX/Trail/NS_Bullet_Trail.uasset"]), "a VFX recolor is fine");
        assert!(!j(&["/Game/Marvel/Data/Skin/DT_SkinTable.uasset"]), "cosmetic data is fine");
    }

    #[test]
    fn names_that_say_what_they_remove() {
        assert!(by_name(Path::new("repakxtra-no-screen-shake_9999999_P.pak")).is_some());
        assert_eq!(by_name(Path::new("NoRecoil_P.pak")).unwrap().0, "Removes weapon recoil", "the few words the list shows");
        assert!(by_name(Path::new("NoRecoil_P.bak_repak")).is_some());
        assert!(by_name(Path::new("No Impact_P.pak")).is_some());
        assert!(by_name(Path::new("NorthStar_Skin_P.pak")).is_none());
    }

    #[test]
    fn a_word_that_only_ends_in_no_removes_nothing() {
        for n in ["Techno Impact VFX", "Casino Bullet Skin", "Volcano Shake Emote", "Domino Tracer", "PianoTracer", "Kimono Muzzle", "No Trace Recolor", "No Bulletin Board", "No Shakespeare", "No Impactful Colors", "techno_impact", "TechnoImpact"] {
            assert!(by_name(Path::new(&format!("{n}_9999999_P.pak"))).is_none(), "{n}");
        }
        for n in ["NoRecoil", "No Recoil", "no-recoil", "no_recoil", "norecoil", "NORECOIL", "NoBulletHoles", "No Tracers", "NoFootsteps", "no footstep sounds", "!NoScreenShake", "no camera shake v2", "Luna NoMuzzle Flash", "NoShake2", "noscreenshake", "nofootsteps", "NOrecoil", "NORecoil", "noscreen_shake", "nocamera-shake", "No Bulletholes", "NoMuzzleflash", "No Footstepsounds", "noimpactframes", "norecoilmod", "norecoilv2_9999999_P", "noscreenshakev2", "nobullettracers", "nobullettrails", "noimpactv3", "nomuzzleflashv2"] {
            assert!(by_name(Path::new(&format!("{n}_9999999_P.pak"))).is_some(), "{n}");
        }
    }

    #[test]
    fn only_a_camera_shake_or_recoil_file_itself_is_flagged() {
        assert!(j(&["Marvel/Content/Marvel/AbilitySystem/1027/102731/CameraShake_102731_Hit.uasset"]));
        assert!(j(&["Marvel/Content/Marvel/AbilitySystem/Common/HitCamshake/CameraShakeHitlow.uasset"]));
        assert!(j(&["Marvel/Content/Marvel/Prototype/Camera/CameraShake/NoAIM/Prototype_CS_NoAim.uasset"]), "one of four the game names CS_ in such a folder");
        assert!(j(&["/Game/Marvel/Blueprints/LevelGameplay/M2206/2206CameraShakeClass.uasset"]));
        for f in ["T_Recoil_Emote_D", "MI_CameraShake_Glow", "SK_Recoil", "NS_Recoil_Flash", "M_Recoil", "SM_Recoil"] {
            assert!(!j(&[&format!("Marvel/Content/Marvel/UI/{f}.uasset")]), "{f}: a picture, a material, a model, or an effect");
        }
        assert!(!j(&["Extras/CameraShakeReference.png", "Marvel/Content/Marvel/Environment/Tokyo/notes.txt"]), "no packages");
        assert!(!j(&["Marvel/Content/Recoil/T_Wall.uasset", "Marvel/Content/MyRecoilPack/WBP_Menu.uasset"]), "a folder's name");
    }

    #[test]
    fn only_maps_that_are_played_count() {
        for f in ["Environment/Lobby/2001/T_A", "Environment/MVP/1011/MI_A", "Environment/ShowItem/Spray/T_A", "Environment/MultiLobby/T_A", "Maps/Lobby/L_A", "Maps/MVP/L_A", "Maps/TeamLobby/L_A", "Maps/MultiLobby/L_A", "Maps/BattlePass/L_A"] {
            assert!(!j(&[&format!("Marvel/Content/Marvel/{f}.uasset")]), "{f}");
        }
        assert!(!j(&["Marvel/Content/Marvel/Maps/Lobby/2001/L_Lobby.umap", "Marvel/Content/Marvel/UI/BattlePass/S11/L_Show.umap", "Marvel/Content/Marvel/UI/Activity/L_A.umap"]), "scenes nobody plays in");
        assert!(!j(&["Marvel/Content/ModTools/Preview.umap"]), "a map of the mod's own, in none of the game's folders");
        for f in ["Environment/Tokyo/T_A.uasset", "Environment/Common/T_A.uasset", "Environment/PracticeRange/T_A.uasset", "Maps/PracticeRange/L_A.umap", "Maps/TokyoE01/L_A.umap", "Environment/5024/L_A.umap", "Environment/MaterialLibrary/M_A.uasset"] {
            assert!(j(&[&format!("Marvel/Content/Marvel/{f}")]), "{f}");
        }
        assert!(j(&["Marvel/Content/Marvel/Maps/Lobby/L_A.umap", "Marvel/Content/Marvel/Environment/Tokyo/T_Wall.uasset"]), "one played map is enough");
    }

    #[test]
    fn plugins_are_sorted_into_kinds() {
        let t = tempfile::tempdir().unwrap();
        let w = t.path();
        fs::create_dir_all(w.join("plugins")).unwrap();
        fs::write(w.join("plugins/PyStubber.asi"), "x").unwrap();
        fs::write(w.join("plugins/Other.asi"), "x").unwrap();
        fs::write(w.join("winmm.dll"), "x").unwrap();
        fs::write(w.join("Marvel-Win64-Shipping.exe"), "x").unwrap();
        fs::write(w.join("steam_api64.dll"), "x").unwrap();
        assert!(plugins_in(&w.join("no-such-folder")).unwrap().is_empty(), "no game folder: no plugins, not an error");
        let mut got: Vec<_> = plugins_in(w).unwrap().into_iter().map(|p| (p.name, p.place, p.kind)).collect();
        got.sort();
        assert_eq!(got, [("Other.asi".into(), "plugins".into(), "unknown"), ("PyStubber.asi".into(), "plugins".into(), "banned"), ("winmm.dll".into(), "".into(), "unknown")]);
    }
}
