//! repakxtra: decrypts encrypted mod containers for the Mod Updater: each block in place, every chunk read back before the swap
//! a container in several parts, or with no compressed block, keeps the earlier engine; its .pak is never changed
use std::path::{Path, PathBuf};

use crate::xtra_bundle::companion;

/// encrypted per the header flag, which the game's check fails on; a file held by another program keeps its earlier answer
pub(crate) fn encrypted(utoc: &Path) -> bool {
    type Seen = std::collections::HashMap<PathBuf, (Option<(u64, u64)>, bool)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let stamp = crate::xtra_broken::file_stamp(utoc);
    let now = encrypted_or_held(utoc);
    let same = crate::xtra_broken::file_stamp(utoc) == stamp; // the header and the stamp are one file's
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    match now {
        Ok(is) => {
            if same {
                seen.insert(utoc.to_path_buf(), (stamp, is));
                return is;
            }
            seen.remove(utoc);
            encrypted_or_held(utoc).unwrap_or(false) // another file now: what that one is
        }
        Err(_) => same && seen.get(utoc).is_some_and(|s| s.0 == stamp && s.1),
    }
}

/// `encrypted`, or the refusal when another program keeps the file from being read: not known then, never "no".
fn encrypted_or_held(utoc: &Path) -> Result<bool, String> {
    let mut head = [0u8; 81];
    match std::fs::File::open(utoc).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)) {
        Ok(()) => Ok(head.starts_with(b"-==--==--==--==-") && head[80] & 2 != 0),
        Err(e) => crate::xtra_ops::io(&e).map_or(Ok(false), |e| Err(crate::xtra_ops::refusal(e))),
    }
}

/// one UAssetTool request writing from to to; encrypt and decrypt then read back every chunk, deobfuscate does not (decrypt_to does)
fn tool(action: &str, from: &Path, to: &Path) -> Result<(), String> {
    let mut request = serde_json::json!({ "action": action, "file_path": from, "output_path": to });
    if action != "encrypt_iostore" {
        request["aes_key"] = crate::install_mod::AES_KEY_HEX.into();
    }
    let answer = uasset_toolkit::invoke_json(&request.to_string()).map_err(|e| no_key(&e.to_string()))?;
    let answer: serde_json::Value = serde_json::from_str(&answer).map_err(|e| no_key(&e.to_string()))?;
    if answer["success"] != true {
        return Err(no_key(answer["message"].as_str().unwrap_or("The tool could not do it")));
    }
    Ok(())
}

/// An error that quotes the request never shows the key in it.
fn no_key(msg: &str) -> String {
    let at = msg.to_ascii_lowercase().find(&crate::install_mod::AES_KEY_HEX.to_ascii_lowercase());
    at.map_or_else(|| msg.to_string(), |i| no_key(&format!("{}(key){}", &msg[..i], &msg[i + crate::install_mod::AES_KEY_HEX.len()..])))
}

/// Oodle as the app loads it, for the checks of a copy written here.
fn unpack(data: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; size];
    (crate::xtra_iostore_read::oodle(data, &mut out)? == size).then_some(out)
}

/// `out` written and checked by the app's own code. False when UAssetTool is to do it, an error when it may not.
fn by_itself(toc: &Path, make: impl FnOnce() -> Result<usize, String>) -> Result<bool, String> {
    if !crate::xtra_native_route::enabled() {
        return Ok(false);
    }
    Ok(crate::xtra_native_route::or_tool(&toc.file_name().unwrap_or_default().to_string_lossy(), make())?.is_some())
}

/// Writes `toc` decrypted to `out` (a .utoc in the staging folder `work`) and checks it. Nothing outside `work` changes.
fn decrypt_to(toc: &Path, out: &Path, work: &Path) -> Result<(), String> {
    let own = || {
        // with no compressed block nothing would show a wrong key
        if crate::xtra_container::old_engine(toc)? {
            return Err("it has several parts or no compressed block".into());
        }
        crate::xtra_container::decrypt_copy(toc, out, crate::install_mod::AES_KEY_HEX)?;
        crate::xtra_container::read_back(toc, out, crate::install_mod::AES_KEY_HEX, &unpack)
    };
    // a half written copy never stays where the tool is to write
    let own = || own().inspect_err(|_| for f in [out.to_path_buf(), companion(out, "ucas")] { let _ = std::fs::remove_file(f); });
    if by_itself(toc, own)? {
        // read_back compared every table, name, and block with the mod's
    } else if crate::xtra_container::old_engine(toc)? {
        tool("decrypt_iostore", toc, out)?; // it reads every chunk back itself
    } else {
        // the tool copies the .pak beside its source, so the source sits in a work folder and never a complete set lands in ~mods
        let from = work.join("from");
        std::fs::create_dir(&from).map_err(|e| e.to_string())?;
        let src = from.join(toc.file_name().ok_or("Invalid mod filename")?);
        for x in ["utoc", "ucas"] {
            let (a, b) = (companion(toc, x), companion(&src, x));
            std::fs::hard_link(&a, &b).or_else(|_| std::fs::copy(&a, &b).map(|_| ())).map_err(|e| format!("Could not stage its .{x}: {e}"))?;
        }
        tool("deobfuscate_iostore", &src, out)?;
        let oodle = crate::xtra_container::oodle().ok_or("Oodle is not loaded, so the decrypted copy could not be checked")?;
        crate::xtra_container::read_back(toc, out, crate::install_mod::AES_KEY_HEX, &oodle)?;
        let list = |p: &Path, key: Option<&str>| uasset_toolkit::list_iostore_files(&p.to_string_lossy(), key).map(|l| l.files).map_err(|e| no_key(&e.to_string()));
        let files = list(out, None)?;
        if files.is_empty() || files != list(toc, Some(crate::install_mod::AES_KEY_HEX))? {
            return Err("The decrypted copy lists other files than the mod".into());
        }
    }
    if !companion(out, "ucas").is_file() || encrypted(out) {
        return Err("The decrypted copy is incomplete".into());
    }
    Ok(())
}

#[cfg(test)]
fn decrypt(mod_path: &Path) -> Result<PathBuf, String> {
    decrypt_with(mod_path, &|_, _| Ok(crate::xtra_never_touch::pass_for_tests()))
}

/// decrypts the mod in place, keeping its file time so date checks still know when it was made; guard is asked before and at the swap
fn decrypt_with(mod_path: &Path, guard: &dyn Fn(&[PathBuf], &[PathBuf]) -> Result<crate::xtra_never_touch::Pass, String>) -> Result<PathBuf, String> {
    crate::xtra_identity::upstream_guard().map_err(crate::xtra_ops::refused)?;
    let (toc, cas) = (companion(mod_path, "utoc"), companion(mod_path, "ucas"));
    if !toc.is_file() || !cas.is_file() {
        return Err("This mod has no .utoc and .ucas to decrypt.".into());
    }
    if !encrypted_or_held(&toc)? {
        return Ok(toc);
    }
    let _mutation = crate::xtra_mutation::alone("updating it").map_err(crate::xtra_ops::refused)?;
    let allowed = || {
        crate::xtra_lock::change_always(&[&toc]).map_err(crate::xtra_ops::refusal)?;
        // a file another program holds cannot be swapped: a refusal too, said before and not half way
        let held = [&toc, &cas].into_iter().any(|f| crate::xtra_lock::is_open(f)).then(|| crate::xtra_ops::io(&std::io::Error::from_raw_os_error(32))).flatten();
        held.map_or(Ok(()), |e| Err(crate::xtra_ops::refusal(e)))
    };
    allowed()?;
    let touched = || -> Vec<PathBuf> { [toc.clone(), cas.clone()].into_iter().chain(crate::xtra_bundle::mains(&toc).into_iter().filter(|p| p.is_file())).collect() };
    guard(&touched(), &[])?; // repakxtra: read now, under the gate, before anything is decrypted
    let parent = toc.parent().ok_or("The mod has no folder")?;
    // a staging folder the start-up sweep removes if this is cut short (xtra_bundle::sweep_staging)
    let work = tempfile::Builder::new().prefix(".repakxtra-encrypt-").tempdir_in(parent).map_err(|e| e.to_string())?;
    let out = work.path().join(toc.file_name().ok_or("Invalid mod filename")?);
    decrypt_to(&toc, &out, work.path()).map_err(|e| format!("{}. The mod was not changed.", e.trim_end_matches('.')))?;
    let out_cas = companion(&out, "ucas");
    crate::xtra_made::stamp(&[&out, &out_cas], crate::xtra_made::made_at(&toc));
    allowed()?; // the game may have started, or loaded it, while it was decrypted
    let pass = guard(&touched(), &[])?; // repakxtra: and right before the swap: one swapped in meanwhile is read too
    crate::xtra_lock::strictly(|| pass.replace_all(&[(out, toc.clone()), (out_cas, cas)])).map_err(crate::xtra_ops::refusal)?;
    encrypted(&toc); // read again now: the decrypted one has the size and time of the one before it
    Ok(toc)
}

/// pipeline.ts: whether the mod at `mod_path` is an encrypted container.
#[tauri::command]
pub fn xtra_mod_encrypted(mod_path: String) -> Result<bool, String> {
    encrypted_or_held(&companion(Path::new(&mod_path), "utoc"))
}

/// `decrypt_with`, only while the mod is still what an install put in (None: whatever is there).
fn decrypt_installed(mod_path: &Path, installed_as: Option<&str>, guard: &dyn Fn(&[PathBuf], &[PathBuf]) -> Result<crate::xtra_never_touch::Pass, String>) -> Result<PathBuf, String> {
    decrypt_with(mod_path, &|touched, dest| {
        crate::xtra_vfx_names::still_installed(mod_path, installed_as)?;
        guard(touched, dest)
    })
}

/// pipeline.ts: decrypts the mod at `mod_path` in place (a decrypt-only update). Returns its .utoc.
#[tauri::command]
pub async fn xtra_decrypt_mod(mod_path: String, installed_as: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || decrypt_installed(Path::new(&mod_path), installed_as.as_deref(), &crate::xtra_never_touch::guarded).map(|p| p.to_string_lossy().into_owned())).await.map_err(|e| e.to_string())?
}

/// the packed update in the run's folder is encrypted again before it replaces the plain copy in the mods folder
#[tauri::command]
pub async fn xtra_encrypt_staged(utoc: String, staged_snapshot: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let toc = PathBuf::from(utoc);
        use crate::xtra_vfx_names::{confirm_snapshot, snapshot};
        let mut files = confirm_snapshot(&toc, &staged_snapshot)?;
        if files.len() != 3 { return Err("Expected a single staged payload.".into()); }
        crate::xtra_lock::output(&toc).map_err(crate::xtra_ops::refusal)?;
        let dir = tempfile::Builder::new().prefix("encrypt-").tempdir_in(toc.parent().ok_or("No folder")?).map_err(|e| e.to_string())?;
        let out = dir.path().join(toc.file_name().ok_or("No file name")?);
        let own = || {
            crate::xtra_container::encrypt_copy(&toc, &out, crate::install_mod::AES_KEY_HEX)?;
            crate::xtra_container::same_chunks(&toc, &out, crate::install_mod::AES_KEY_HEX, &unpack)
        };
        let own = || own().inspect_err(|_| for f in [out.clone(), companion(&out, "ucas")] { let _ = std::fs::remove_file(f); });
        if !by_itself(&toc, own)? {
            tool("encrypt_iostore", &toc, &out)?;
        }
        crate::xtra_lock::output(&toc).map_err(crate::xtra_ops::refusal)?; // that took a while
        confirm_snapshot(&toc, &staged_snapshot)?;
        // Preserve the verified PAK and give the two new files their destination paths before the moves.
        let encrypted = crate::xtra_uat_cli::files_of(&out).filter(|f| f.len() == 2).ok_or("Incomplete encrypted update")?;
        for ((path, size, modified), (from, len, time)) in files.iter_mut().zip(encrypted) {
            std::fs::rename(from, &*path).map_err(|e| e.to_string())?;
            (*size, *modified) = (len, time);
        }
        let token = snapshot(&files);
        confirm_snapshot(&toc, &token)?;
        Ok(token)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// compares the two engines on real encrypted mods in a temp folder, touching nothing in the library; needs REPAKXTRA_DECRYPT_DIR set
    #[test]
    #[ignore]
    fn both_engines_agree() {
        let Some(dir) = std::env::var_os("REPAKXTRA_DECRYPT_DIR").map(PathBuf::from) else { return };
        let mut raw_done = false;
        for toc in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")) {
            let name = toc.file_name().unwrap().to_string_lossy().into_owned();
            let d = tempfile::tempdir().unwrap();
            let toc = if encrypted(&toc) { toc } else {
                let made = d.path().join(&name);
                tool("encrypt_iostore", &toc, &made).unwrap();
                made
            };
            let (old_dir, new_dir) = (d.path().join("old"), d.path().join("new"));
            [&old_dir, &new_dir].iter().for_each(|p| std::fs::create_dir(p).unwrap());
            let (old, new) = (old_dir.join(&name), new_dir.join(&name));
            let t = std::time::Instant::now();
            let a = tool("decrypt_iostore", &toc, &old);
            let old_s = t.elapsed().as_secs_f32();
            let t = std::time::Instant::now();
            let kind = crate::xtra_container::old_engine(&toc);
            let b = decrypt_to(&toc, &new, &new_dir);
            let new_s = t.elapsed().as_secs_f32();
            println!("{name}: kept for the old engine {kind:?}, old {a:?} {old_s:.2} s, chosen {b:?} {new_s:.2} s");
            assert_eq!(a.is_ok(), b.is_ok(), "{name}");
            if a.is_err() {
                continue;
            }
            assert!(!new_dir.join(&name).with_extension("pak").exists(), "no complete set in the staging folder");
            // chunk by chunk: the same ids, each with the same bytes
            let oodle = crate::xtra_container::oodle().unwrap();
            let chunks = |p: &Path| crate::xtra_container::plain_chunks(p, &oodle).unwrap();
            let (x, y) = (chunks(&old), chunks(&new));
            assert!(!x.is_empty() && x == y, "{name}: {} and {} chunks", x.len(), y.len());
            println!("{name}: {} chunks, {} bytes unpacked, the same from both", x.len(), x.values().map(Vec::len).sum::<usize>());
            let key = crate::install_mod::AES_KEY_HEX;
            let bytes = |p: &Path| (std::fs::read(p).unwrap(), std::fs::read(companion(p, "ucas")).unwrap());
            if kind == Ok(false) {
                let theirs = old_dir.join("deobfuscated.utoc");
                tool("deobfuscate_iostore", &toc, &theirs).unwrap();
                assert!(bytes(&theirs) == bytes(&new), "{name}: the same files from the tool and from here");
            }
            // and encrypted again, by both
            let (theirs, ours) = (old_dir.join("e-tool.utoc"), new_dir.join("e-own.utoc"));
            let t = std::time::Instant::now();
            tool("encrypt_iostore", &new, &theirs).unwrap();
            let tool_s = t.elapsed().as_secs_f32();
            let t = std::time::Instant::now();
            crate::xtra_container::encrypt_copy(&new, &ours, key).unwrap();
            crate::xtra_container::same_chunks(&new, &ours, key, &unpack).unwrap();
            let own_s = t.elapsed().as_secs_f32();
            assert_eq!(crate::xtra_container::same_chunks(&theirs, &ours, key, &unpack), Ok(y.len()), "{name}");
            let (a, b) = (bytes(&theirs).0, bytes(&ours).0);
            // version, header size, chunk count, block entry, block size, parts, container id, key id, flags
            for r in [0..28, 32..48, 52..56, 56..64, 64..81] {
                println!("{name}: header {r:?} the same {}", a[r.clone()] == b[r.clone()]);
            }
            println!("{name}: encrypted, tool {tool_s:.2} s, here {own_s:.2} s, .ucas {} and {}", bytes(&theirs).1.len(), bytes(&ours).1.len());
            // the kind with no compressed block: the old engine takes it, and its chunks are still the same
            if !raw_done && y.len() > 20 {
                raw_done = true;
                let raw = d.path().join("zz-no-compressed-block.utoc");
                crate::xtra_container::store_raw(&new, &raw, Some(crate::install_mod::AES_KEY_HEX), &oodle);
                assert_eq!(crate::xtra_container::old_engine(&raw), Ok(true));
                let (dir, out) = (d.path().join("raw"), d.path().join("raw").join("zz-no-compressed-block.utoc"));
                std::fs::create_dir(&dir).unwrap();
                decrypt_to(&raw, &out, &dir).unwrap();
                assert!(chunks(&out) == y);
                assert!(!dir.join("from").exists(), "the new engine was not asked");
                println!("zz-no-compressed-block.utoc (from {name}): the old engine, {} chunks the same", y.len());
                // Recompress on an uncompressed one: a staged copy, swapped in whole
                let lib = d.path().join("lib");
                std::fs::create_dir(&lib).unwrap();
                let plain = lib.join("zz-uncompressed.utoc");
                crate::xtra_container::store_raw(&new, &plain, None, &oodle);
                let size = std::fs::metadata(companion(&plain, "ucas")).unwrap().len();
                crate::recompress_iostore_staged(&plain).unwrap();
                assert!(std::fs::metadata(companion(&plain, "ucas")).unwrap().len() < size && chunks(&plain) == y);
                assert_eq!(std::fs::read_dir(&lib).unwrap().count(), 2, "no staging folder stays");
                println!("zz-uncompressed.utoc: recompressed, {} chunks the same", y.len());
            }
            // a corrupted copy must not pass: a byte of every megabyte, one at a time
            if kind == Ok(false) {
                let cas = companion(&new, "ucas");
                let good = std::fs::read(&cas).unwrap();
                for at in (0..good.len()).step_by(good.len().div_ceil(12)) {
                    let mut bad = good.clone();
                    bad[at] ^= 0x10;
                    std::fs::write(&cas, &bad).unwrap();
                    assert!(crate::xtra_container::read_back(&toc, &new, crate::install_mod::AES_KEY_HEX, &oodle).is_err(), "{name}: byte {at}");
                }
                println!("{name}: 12 corrupted copies rejected");
            }
        }
    }

    #[test]
    fn an_error_never_shows_the_key() {
        let key = crate::install_mod::AES_KEY_HEX;
        for k in [key.to_string(), key.to_lowercase()] {
            let shown = no_key(&format!("bad request {k} and {k}"));
            assert_eq!(shown, "bad request (key) and (key)");
        }
    }

    #[test]
    fn decrypt_asks_the_mod_updaters_door_before_it_changes_anything() {
        // a never-touch mod beside the encrypted .utoc means nothing is decrypted or swapped
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.ucas"]);
        std::fs::write(f.p("A_P.pak"), "../../../Marvel/Content/FOV/BP_Fov.uasset").unwrap();
        let toc = f.p("A_P.utoc");
        let mut head = b"-==--==--==--==-".to_vec();
        head.resize(144, 0);
        head[80] = 11;
        std::fs::write(&toc, head).unwrap();
        let before = f.tree();
        let read = |p: &Path| -> Result<crate::xtra_never_touch::Listing, String> { Ok(crate::xtra_never_touch::Listing { mount: String::new(), files: String::from_utf8_lossy(&std::fs::read(p).map_err(|e| e.to_string())?).lines().map(String::from).collect() }) };
        let asked = std::cell::Cell::new(0);
        let guard = |t: &[PathBuf], d: &[PathBuf]| { asked.set(asked.get() + 1); crate::xtra_never_touch::guarded_with(t, d, &read) };
        assert_eq!(decrypt_with(&toc, &guard).err(), Some(crate::xtra_never_touch::refusal()));
        assert_eq!(asked.get(), 1, "asked before decrypting");
        // an update of its own never decrypts a copy that took the installed one's place
        let replaced = decrypt_installed(&toc, Some("another copy"), &guard).unwrap_err();
        assert!(replaced.contains("took its place") && asked.get() == 1, "{replaced}");
        assert_eq!(f.tree(), before, "nothing changed");
    }

    #[test]
    fn decrypt_refuses_when_a_main_could_be_another_mods() {
        // a main file that could belong to another mod (an older tool's off copy beside an ordinary .utoc) stops the decrypt
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.utoc", "A_P.ucas", "A_P.pak.ucas"]);
        std::fs::write(f.p("A_P.pak.bak_repak"), "../../../Marvel/Content/FOV/BP_Fov.uasset").unwrap();
        let toc = f.p("A_P.pak.utoc");
        let mut head = b"-==--==--==--==-".to_vec();
        head.resize(144, 0);
        head[80] = 11;
        std::fs::write(&toc, head).unwrap();
        let before = f.tree();
        let read = |p: &Path| -> Result<crate::xtra_never_touch::Listing, String> { Ok(crate::xtra_never_touch::Listing { mount: String::new(), files: vec![format!("x/{}", p.display())] }) };
        let guard = |t: &[PathBuf], d: &[PathBuf]| crate::xtra_never_touch::guarded_with(t, d, &read);
        assert_eq!(decrypt_with(&toc, &guard).err(), Some(crate::xtra_ops::refused(crate::xtra_never_touch::UNSURE)));
        assert_eq!(f.tree(), before, "nothing changed");
    }

    #[test]
    fn a_decrypt_refused_for_the_moment_says_so() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "A_P.ucas"]);
        let toc = f.p("A_P.utoc");
        let mut head = b"-==--==--==--==-".to_vec();
        head.resize(144, 0);
        head[80] = 11;
        std::fs::write(&toc, head).unwrap();
        let before = f.tree();
        let marked = |r: Result<PathBuf, String>| r.unwrap_err().starts_with("[refused] ");
        f.state("");
        f.run(|| assert!(marked(decrypt(&toc)), "the game runs"));
        f.loaded(&["A_P"]);
        f.run(|| assert!(marked(decrypt(&toc)), "the game has it loaded"));
        with(vec![Game { bypass: true, ..f.game.clone() }], || assert!(marked(decrypt(&toc)), "Allow mod changes never opens it for Decrypt"));
        let backup = crate::xtra_mutation::alone("a backup").unwrap();
        assert!(marked(decrypt(&toc)), "a backup runs");
        drop(backup);
        let change = crate::xtra_mutation::edit().unwrap();
        assert!(marked(decrypt(&toc)), "another mod change runs");
        drop(change);
        #[cfg(windows)]
        for (p, share) in [("A_P.utoc", 3), ("A_P.ucas", 3), ("A_P.utoc", 0), ("A_P.ucas", 0)] {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(share).open(f.p(p)).unwrap();
            assert!(marked(decrypt(&toc)), "another program has {p} open, and no game runs");
        }
        assert!(!marked(decrypt(&toc)), "what is not a container is a failure");
        assert_eq!(f.tree(), before, "nothing changed");
    }

    #[test]
    fn the_header_flag_says_encrypted() {
        let d = tempfile::tempdir().unwrap();
        let toc = |flags: u8| {
            let mut b = b"-==--==--==--==-".to_vec();
            b.resize(144, 0);
            b[80] = flags;
            let p = d.path().join(format!("{flags}.utoc"));
            std::fs::write(&p, b).unwrap();
            p
        };
        assert!(encrypted(&toc(11)) && encrypted(&toc(10)), "Compressed, Encrypted, Indexed and the obfuscated kind without Indexed");
        assert!(!encrypted(&toc(9)), "Compressed and Indexed");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let (known, other) = (d.path().join("11.utoc"), d.path().join("10b.utoc"));
            std::fs::copy(d.path().join("10.utoc"), &other).unwrap();
            let hold = |p: &Path| std::fs::OpenOptions::new().read(true).share_mode(0).open(p).unwrap();
            let _held = (hold(&known), hold(&other), hold(&d.path().join("9.utoc")));
            assert!(encrypted(&known), "held now, read before: what it was");
            assert!(!encrypted(&other) && !encrypted(&d.path().join("9.utoc")), "never read, and read as plain");
        }
        std::fs::write(d.path().join("short.utoc"), b"-==-").unwrap();
        assert!(!encrypted(&d.path().join("short.utoc")) && !encrypted(&d.path().join("missing.utoc")));
    }
}
