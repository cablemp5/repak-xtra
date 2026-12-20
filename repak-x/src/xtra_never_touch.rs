//! repakxtra: screen shake and FOV slider mods are never touched by the Mod Updater; a mod counts as one when its listing shows an FOV slider or screen
//! shake package A mod whose listing cannot be read gets no badge it cannot prove

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the Mod Updater says when it refuses one.
pub(crate) const REFUSED: &str = "The Mod Updater never changes a screen shake or FOV slider mod, so it left this one as it is.";

/// a file's key from the game's mount root, lowercased; other roots give None, so an unsure path never gets a mark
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

/// a game camera shake, never a recoil one, and never a picture, material, model or effect that only has the word in its name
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

/// tagged [never] so the window tells this refusal apart: no retry, and the rest of the set goes on
pub(crate) fn refusal() -> String {
    crate::xtra_ops::refused(format!("[never] {REFUSED}"))
}

/// a .utoc's paths already carry their mount root, so its mount is empty; a .pak's paths sit under its mount point
#[derive(Debug, Default, Clone)]
pub(crate) struct Listing {
    pub mount: String,
    pub files: Vec<String>,
}

impl Listing {
    /// puts the mount point in front, so a .pak's paths match a .utoc's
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

/// reads through the crash-loop guard, never from cache; a reader that cannot start counts as an unread index, not a crash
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

/// groups each mod's files by the placement rule, once per mod; a mod with no index, or a file whose owner is unknown, cannot be told
/// A mod none of whose files exist is left out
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
        // a file whose owner cannot be told could be this mod's, so the mod is unknown whichever base asks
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

/// a protected package in any readable index wins; unknown only when none proves it and one cannot be read, or there is no index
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
            // an empty index proves nothing when it is a .utoc or a lone .pak; an IoStore stub beside a readable .utoc is empty by design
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

/// the only way the Mod Updater's code changes a mod's files; only guarded makes one, so no change skips the check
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

/// the one door every Mod Updater file change passes under the gate; refuses never-touch, unreadable or untellable mods, and taken destinations
pub(crate) fn guarded(touched: &[PathBuf], dest_occupied: &[PathBuf]) -> Result<Pass, String> {
    guarded_with(touched, dest_occupied, &native_read)
}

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

/// true for never-touch, false for ordinary, None when it cannot be told now
/// A known answer is cached while the indexes keep their size and time; an unknown one lasts only for this scan
pub(crate) fn never_touch_at(path: &Path, game: &str) -> Option<bool> {
    notice(path, game, crate::xtra_vfx::parser_id(), &crate::app_dir().join("mod-notices"), &native_read)
}

/// an unknown answer never gives Needs update, since the mod may be a screen shake or FOV slider mod
pub(crate) fn no_needs_update(answer: Option<bool>) -> bool {
    answer != Some(false)
}

#[cfg(test)]
fn cached_with(path: &Path, read: Read) -> Option<bool> {
    notice(path, "test", "reader", &path.parent().unwrap().join("notices"), read)
}

type Seen = std::collections::HashMap<String, (String, Option<bool>, u64)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn notice_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{:016x}.json", crate::xtra_broken::fingerprint(key)))
}

pub(crate) fn forget_notice(path: &Path) {
    forget_in(path, &crate::app_dir().join("mod-notices"));
}

fn forget_in(path: &Path, dir: &Path) {
    let Some(owner) = crate::xtra_bundle::owner(path) else { return };
    let key = crate::xtra_broken::checked_key(&owner);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.get_or_insert_default().remove(&key);
    let _ = std::fs::remove_file(notice_file(dir, &key));
}

// The old disabled spelling X.pak.bak_repak can belong to X.pak.utoc instead of X.utoc.
fn snapshot(path: &Path, game: &str, reader: &str) -> Option<(String, String, Vec<PathBuf>)> {
    path.to_str()?;
    let owner = crate::xtra_bundle::owner(path)?;
    let indexes = bundles(&[path.to_owned()]).into_iter().next()?;
    let files = crate::xtra_bundle::bundle_files(&owner);
    if game.is_empty() || reader.is_empty() || indexes.is_empty() || !files.iter().any(|p| crate::xtra_bundle::same_name(p, path)) {
        return None;
    }
    let mut id = format!("{}|{game}|{reader}|", env!("REPAKXTRA_NOTICE_LOGIC"));
    let mut actual = Vec::new();
    for p in files {
        let m = p.metadata().ok().filter(|m| m.is_file())?;
        let ns = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        id.push_str(&format!("{}|{}|{ns};", p.to_str()?, m.len()));
        if is_utoc(&p) {
            id.push_str(&crate::xtra_vfx::files_id(&p)?);
        }
        if is_utoc(&p) || crate::xtra_bundle::is_main(&p) { actual.push(p); }
    }
    (indexes == actual).then(|| (crate::xtra_broken::checked_key(&owner), id, indexes))
}

// Serialize with explicit forget so an older in-flight read cannot put the notice back.
fn notice(path: &Path, game: &str, reader: &str, dir: &Path, read: Read) -> Option<bool> {
    let scan = SCAN.load(std::sync::atomic::Ordering::Relaxed);
    let mut entries = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = entries.get_or_insert_default();
    let Some(before) = snapshot(path, game, reader) else {
        return classify(&bundles(&[path.to_owned()]).into_iter().next().unwrap_or_default(), read);
    };
    let (key, id, idx) = &before;
    let unchanged = || snapshot(path, game, reader).as_ref() == Some(&before);
    if let Some((was, answer, when)) = seen.get(key) {
        if was == id && (answer.is_some() || *when == scan) {
            return answer.filter(|_| unchanged());
        }
    }
    let answer = notice_in(&notice_file(dir, key), id, || classify(idx, read), unchanged);
    if answer.is_some() || unchanged() {
        seen.insert(key.clone(), (id.clone(), answer, scan));
    }
    answer
}

fn notice_in(file: &Path, id: &str, read: impl FnOnce() -> Option<bool>, unchanged: impl FnOnce() -> bool) -> Option<bool> {
    if let Some((_, answer)) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<(String, bool)>(&b).ok()).filter(|(was, _)| was == id) {
        return unchanged().then_some(answer);
    }
    let answer = read()?;
    if !unchanged() { return None; }
    if let Some(dir) = file.parent().filter(|d| std::fs::create_dir_all(d).is_ok()) {
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) {
            if serde_json::to_writer(tmp.as_file_mut(), &(id, answer)).is_ok() { let _ = tmp.persist(file); }
        }
    }
    Some(answer)
}

/// answers per path before anything is read or changed: never, ordinary, or unknown
#[tauri::command]
pub async fn xtra_vfx_never_touch(mod_paths: Vec<String>) -> Result<Vec<Answer>, String> {
    crate::blocking(move || Ok(answer_with(&mod_paths, &native_read))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_off_notices_follow_the_index_in_both_directions() {
        let mut got = Vec::new();
        for (first, next) in [(GLOW, FOV), (FOV, GLOW)] {
            let d = tempfile::tempdir().unwrap();
            let off = put(d.path(), "X.pak.bak_repak", GLOW);
            let toc = put(d.path(), "X.pak.utoc", first);
            put(d.path(), "X.pak.ucas", "data");
            assert_eq!(cached_with(&off, &fake), Some(first == FOV));
            std::fs::write(&toc, next).unwrap();
            got.push(cached_with(&off, &fake));
            let owner = crate::xtra_bundle::owner(&off).unwrap();
            let key = crate::xtra_broken::checked_key(&owner);
            let clear_memory = || { SEEN.lock().unwrap().get_or_insert_default().remove(&key); };
            clear_memory();
            assert_eq!(cached_with(&off, &|_| panic!("should hit disk")), Some(next == FOV));
            clear_memory();
            std::fs::write(&toc, first).unwrap();
            assert_eq!(cached_with(&off, &fake), Some(first == FOV));
            put(d.path(), "X.utoc", GLOW);
            assert_eq!(cached_with(&off, &fake), None, "ambiguous owner");
        }
        assert_eq!(got, [Some(true), Some(false)]);
    }

    #[test]
    fn forget_drops_only_the_requested_owner_from_memory_and_disk() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("notices");
        let legacy = put(d.path(), "X.pak.bak_repak", GLOW);
        let toc = put(d.path(), "X.pak.utoc", FOV);
        put(d.path(), "X.pak.ucas", "data");
        let other = put(d.path(), "Y.pak", GLOW);
        let count = std::cell::Cell::new(0);
        let read = |p: &Path| { count.set(count.get() + 1); fake(p) };
        assert_eq!(cached_with(&legacy, &read), Some(true));
        assert_eq!(cached_with(&other, &read), Some(false));
        let n = count.get();
        forget_in(&toc, &dir);
        assert_eq!(cached_with(&other, &read), Some(false));
        assert_eq!(count.get(), n);
        assert_eq!(cached_with(&legacy, &read), Some(true));
        assert!(count.get() > n);
        forget_in(&legacy, &dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        SEEN.lock().unwrap().get_or_insert_default().remove(&crate::xtra_broken::checked_key(&crate::xtra_bundle::base(&other)));
        assert_eq!(cached_with(&other, &|_| panic!("unrelated disk answer lost")), Some(false));
    }

    #[test]
    fn incomplete_or_changing_inputs_are_never_saved() {
        let d = tempfile::tempdir().unwrap();
        let p = put(d.path(), "X.utoc", GLOW);
        assert_eq!(cached_with(&p, &fake), Some(false));
        std::fs::write(&p, FOV).unwrap();
        assert_eq!(cached_with(&p, &fake), Some(true));
        put(d.path(), "X.ucas", "data");
        assert_eq!(cached_with(&p, &|f| { let answer = fake(f); std::fs::write(f, GLOW).unwrap(); answer }), None);
        assert!(!d.path().join("notices").exists());
        assert_eq!(cached_with(&p, &fake), Some(false));
    }

    #[test]
    fn only_a_stable_known_notice_survives_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("notice");
        assert_eq!(notice_in(&file, "a", || None, || true), None);
        assert_eq!(notice_in(&file, "a", || Some(false), || false), None);
        assert!(!file.exists());
        assert_eq!(notice_in(&file, "a", || Some(true), || true), Some(true));
        assert_eq!(notice_in(&file, "a", || panic!("already read"), || false), None);
        assert_eq!(notice_in(&file, "a", || panic!("already read"), || true), Some(true));
        assert_eq!(notice_in(&file, "b", || Some(false), || true), Some(false));
    }

    #[test]
    fn notices_follow_each_bundle_game_and_reader() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("notices");
        let a = put(d.path(), "a.pak", "Marvel/Content/X.uasset");
        let b = put(d.path(), "b.pak", "Marvel/Content/Y.uasset");
        let calls = std::cell::Cell::new(0);
        let read = |path: &Path| { calls.set(calls.get() + 1); fake(path) };
        let scan = |game: &str, reader: &str| {
            for p in [&a, &b] { assert_eq!(notice(p, game, reader, &dir, &read), Some(false)); }
            calls.get()
        };
        assert_eq!(scan("one", "r"), 2);
        assert_eq!(scan("one", "r"), 2);
        std::fs::write(&a, "Marvel/Content/Changed.uasset").unwrap();
        assert_eq!(scan("one", "r"), 3);
        assert_eq!(scan("two", "r"), 5);
        assert_eq!(scan("two", "new"), 7);
        std::fs::write(a.with_extension("ucas"), b"changed").unwrap();
        assert_eq!(scan("two", "new"), 8);
    }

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

    /// test reader: a file's lines are its listing, an @mount first line is the mount point, and '!' cannot be read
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
        // a known answer is kept while the files stay the same; an unknown one lasts one scan and never gives Needs update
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
        put(d.path(), "E_9999999_P.utoc", "");
        let pak = put(d.path(), "E_9999999_P.pak", GLOW);
        assert_eq!(e(guarded_with(&[pak], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)));
        let lone = put(d.path(), "P_9999999_P.pak", "");
        assert_eq!(e(guarded_with(&[lone], &[], &fake)), Some(crate::xtra_ops::refused(UNSURE)));
        // an IoStore stub listing nothing beside a .utoc that reads: fine
        put(d.path(), "S_9999999_P.utoc", GLOW);
        let stub = put(d.path(), "S_9999999_P.pak", "");
        assert!(guarded_with(&[stub], &[], &fake).is_ok());
    }

    #[test]
    fn an_older_tools_off_copy_is_read_with_its_own_container() {
        // an older tool's off copy is read through its own container, not a .utoc named for the mod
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
        // two indexes for one name beside an older off copy: the door cannot tell whose it is, so it is unknown for either mod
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
