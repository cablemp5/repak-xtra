pub mod archives;
pub mod iotoc;
pub mod pak_files;

use crate::install_mod::InstallableMod;
use iotoc::convert_to_iostore_directory;
use log::{error, info, warn};
use pak_files::create_repak_from_pak;
use regex_lite::Regex;
use serde_json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// Number of trailing `9`s an installed mod gets by default.
///
/// The game loads paks in filename order, so Repak-X encodes load priority as the
/// length of the `_99…_P` suffix — 7 nines is priority 1, the baseline (see
/// `set_mod_priority`). Installing must never invent a priority of its own; a
/// longer suffix is only ever carried over from one the user already chose.
pub const BASE_MOD_NINES: usize = 7;

/// File extensions an installed mod can occupy, longest-first so that stacked
/// suffixes like `Mod.utoc.bak_repak` peel off correctly.
const INSTALLED_EXTENSIONS: [&str; 5] = [".bak_repak", ".pak_disabled", ".pak", ".utoc", ".ucas"];

/// Split an installed mod name into its `!` marker, clean base, and 9-suffix length.
///
/// `!Foo_99999999_P` -> `(true, "Foo", Some(8))`, `Foo` -> `(false, "Foo", None)`.
/// The clean base is the mod's identity: everything else is priority decoration.
fn split_mod_name(name: &str) -> (bool, String, Option<usize>) {
    static NINES_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = NINES_RE.get_or_init(|| Regex::new(r"^(.*)_(9+)$").unwrap());

    let has_bang = name.starts_with('!');
    let stem = name.strip_prefix('!').unwrap_or(name);
    let stem = stem.strip_suffix("_P").unwrap_or(stem);

    match re.captures(stem) {
        Some(caps) => (has_bang, caps[1].to_string(), Some(caps[2].len())),
        None => (has_bang, stem.to_string(), None),
    }
}

/// Strip the installed-file extensions from a file name to recover the mod stem.
/// Returns `None` for files that are not installed mod artifacts.
fn installed_stem(file_name: &str) -> Option<String> {
    let mut stem = file_name;
    let mut stripped = false;
    loop {
        match INSTALLED_EXTENSIONS
            .iter()
            .find(|ext| stem.to_lowercase().ends_with(&ext.to_lowercase()))
        {
            Some(ext) => {
                stem = &stem[..stem.len() - ext.len()];
                stripped = true;
            }
            None => break,
        }
    }
    if stripped && !stem.is_empty() {
        Some(stem.to_string())
    } else {
        None
    }
}

/// The `!` and 9-suffix an already-installed copy of this mod uses in `dir` (its highest one when there are several), or
/// None when it is not installed there. An Unranked copy (`Foo.pak`, no suffix) counts too, as `(bang, None)`.
///
/// A reinstall reuses it so the priority and Special (!) the user set through `set_mod_priority` survive instead of
/// quietly dropping back to the baseline, which would also strand the old file as a second entry in the mods list.
fn existing_install(dir: &Path, clean_base: &str) -> Option<(bool, Option<usize>)> {
    if clean_base.is_empty() {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(bool, Option<usize>)> = None;

    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(stem) = file_name.to_str().and_then(installed_stem) else {
            continue;
        };
        let (bang, base, nines) = split_mod_name(&stem);
        // an Unranked copy is exactly the name: "Foo_P" or "Foo_v2" is another file
        let unranked = nines.is_none() && stem.strip_prefix('!').unwrap_or(&stem).eq_ignore_ascii_case(clean_base);
        if base.eq_ignore_ascii_case(clean_base) && (nines.is_some() || unranked) && best.map_or(true, |(_, n)| nines > n) {
            best = Some((bang, nines));
        }
    }

    best
}

/// repakxtra: a reinstall keeps an installed mod's exact priority and Special, Unranked included; only a fresh install gets the baseline name
fn install_name(dir: &Path, incoming: &str) -> String {
    let (_, clean_base, _) = split_mod_name(incoming);
    match existing_install(dir, &clean_base) {
        Some((bang, Some(n))) => format!("{}{clean_base}_{}_P", if bang { "!" } else { "" }, "9".repeat(n)),
        Some((bang, None)) => format!("{}{clean_base}", if bang { "!" } else { "" }),
        None => normalize_mod_base_name(incoming, BASE_MOD_NINES),
    }
}

/// Fail early, before anything is deleted, when an installed copy of this mod is
/// held open by another process (typically the game with the mod still loaded).
///
/// Cleanup runs before the IoStore is written, and the game keeps the old
/// `.ucas`/`.utoc` open without write sharing. Without this check the `.pak` is
/// removed, the `.ucas` is not, and the tool then fails writing over it, leaving a
/// half-deleted mod behind.
fn ensure_mod_not_locked(output_dir: &Path, base_name: &str) -> Result<(), String> {
    let (_, clean_base, _) = split_mod_name(base_name);
    let entries = fs::read_dir(output_dir).map_err(|e| e.to_string())?;

    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let lower = name.to_lowercase();
        if !(lower.ends_with(".pak") || lower.ends_with(".utoc") || lower.ends_with(".ucas")) {
            continue;
        }
        let Some(stem) = installed_stem(name) else {
            continue;
        };
        let (_, base, _) = split_mod_name(&stem);
        if !stem.eq_ignore_ascii_case(base_name) && !base.eq_ignore_ascii_case(&clean_base) {
            continue;
        }

        // Write access without truncating: fails with a sharing violation while
        // another process holds the file open.
        if let Err(e) = fs::OpenOptions::new().write(true).open(entry.path()) {
            if let Some(msg) = crate::xtra_ops::io(&e) {
                return Err(msg); // repakxtra: the shared game open or file in use dialog, with Retry
            }
            if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32) {
                return Err(format!(
                    "'{}' is in use by another process. Close the game (or unload the mod) and try again; nothing was changed.",
                    name
                ));
            }
        }
    }
    Ok(())
}

/// lists the on, off, IoStore and other-priority copies a reinstall replaces; they move aside only once the new build exists
fn existing_mod_variants(output_dir: &Path, base_name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let variants = [
        format!("{}.pak", base_name),
        format!("{}.bak_repak", base_name),
        format!("{}.pak.bak_repak", base_name),
        format!("{}.pak_disabled", base_name),
    ];

    for variant in &variants {
        let path = output_dir.join(variant);
        if path.exists() {
            found.push(path);
        }
    }

    let iostore_extensions = ["utoc", "ucas"];
    for ext in &iostore_extensions {
        let variants = [
            format!("{}.{}", base_name, ext),
            format!("{}.{}.bak_repak", base_name, ext),
            format!("{}.{}.pak_disabled", base_name, ext),
        ];
        for variant in &variants {
            let path = output_dir.join(variant);
            if path.exists() {
                found.push(path);
            }
        }
    }

    // Finally, sweep copies of the same mod installed under a different
    // priority suffix (a leftover `Mod_99999999_P.pak` next to the incoming
    // `Mod_9999999_P.pak`). The app keys a mod on its clean base name, so those
    // would show up as a duplicate entry rather than as a second mod.
    let (_, clean_base, _) = split_mod_name(base_name);
    if clean_base.is_empty() {
        return found;
    }

    let entries = match fs::read_dir(output_dir) {
        Ok(e) => e,
        Err(_) => return found,
    };

    // repakxtra: Mod Updater copies go too: else the next update starts from the old original and judges by its date
    let updater = [
        crate::xtra_vfx::broken_stem(base_name),
        crate::xtra_vfx::original_stem(base_name),
        crate::xtra_vfx::partial_stem(base_name),
        crate::xtra_vfx::fixed_stem(base_name),
    ];
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(stem) = file_name.to_str().and_then(installed_stem) else {
            continue;
        };
        if stem.eq_ignore_ascii_case(base_name) {
            continue; // handled by the exact-name passes above
        }
        if updater.iter().any(|u| u.eq_ignore_ascii_case(&stem)) {
            found.push(entry.path());
            continue;
        }
        let (_, base, nines) = split_mod_name(&stem);
        // Require a 9-suffix so unrelated files that merely share the base name
        // are never touched.
        if nines.is_none() || !base.eq_ignore_ascii_case(&clean_base) {
            continue;
        }

        found.push(entry.path());
    }
    found
}

/// repakxtra: builds in a private folder and swaps in only on success, so a failed build leaves the installed copy as it was
/// the replaced copy goes to Recently deleted in that same step
#[cfg(test)]
fn install_staged(output_dir: &Path, base: &str, source: &Path, build: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    install_staged_as(output_dir, base, source, &[], false, build)
}

/// an update is one swap: replaced files move in the same step, so a lock in between leaves the old version intact
#[cfg(test)]
pub(crate) fn install_staged_as(output_dir: &Path, base: &str, source: &Path, replaces: &[PathBuf], off: bool, build: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    install_staged_guarded(output_dir, base, source, replaces, off, None, build)
}

fn install_staged_guarded(output_dir: &Path, base: &str, source: &Path, replaces: &[PathBuf], off: bool, guard: Option<&crate::xtra_copy::Guard>, build: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let made = crate::xtra_made::made_at(source);
    let staging = crate::xtra_bundle::staging_dir(output_dir, "installing")?;
    let result = build(&staging).and_then(|_| {
        let moves: Vec<(PathBuf, PathBuf)> = fs::read_dir(&staging)
            .map_err(|e| e.to_string())?
            .flatten()
            .filter(|e| e.file_type().map_or(false, |t| t.is_file()))
            .map(|e| {
                let to = output_dir.join(e.file_name());
                let on = to.extension().is_some_and(|x| x.eq_ignore_ascii_case("pak"));
                (e.path(), if off && on { crate::xtra_bundle::companion(&to, "bak_repak") } else { to })
            })
            .collect();
        if moves.is_empty() {
            return Err("The install produced no files".to_string());
        }
        crate::xtra_made::stamp(&moves.iter().map(|(from, _)| from.as_path()).collect::<Vec<_>>(), made);
        if let Some(guard) = guard {
            return guard.replace(&moves);
        }
        let mut old = existing_mod_variants(output_dir, base);
        old.extend(replaces.iter().cloned());
        crate::xtra_bundle::replace_all_retiring(&moves, &old).map(|_| ())
    });
    let _ = fs::remove_dir_all(&staging);
    result
}

/// a name no installed copy holds (on, off, IoStore, any priority, Mod Updater copies); Name (1) then gets (2), not (1) (1)
pub fn free_name(output_dir: &Path, name: &str) -> String {
    free_name_beside(output_dir, name, &[])
}

/// `free_name`, with `planned` (the stems other mods of the same step go to) taken too.
pub(crate) fn free_name_beside(output_dir: &Path, name: &str, planned: &[String]) -> String {
    let same = |stem: &str| split_mod_name(stem).1.to_lowercase();
    let planned: Vec<String> = planned.iter().map(|p| same(p)).collect();
    let free = |stem: &str| existing_mod_variants(output_dir, stem).is_empty() && !planned.contains(&same(stem));
    if free(name) {
        return name.to_string();
    }
    let (bang, base, nines) = split_mod_name(name);
    // `Name (3)` counts on from its own name: the number is the copy's, not part of the mod's name
    let root = base.rsplit_once(" (").filter(|(_, n)| n.strip_suffix(')').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))).map_or(base.as_str(), |(r, _)| r).to_string();
    (1..)
        .map(|n| format!("{}{root} ({n})_{}_P", if bang { "!" } else { "" }, "9".repeat(nines.unwrap_or(BASE_MOD_NINES))))
        .find(|c| free(c))
        .unwrap_or_else(|| name.to_string())
}

/// Recursively copy a directory and all its contents to a destination
fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !dst.exists() {
        fs::create_dir_all(dst)?;
    }

    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());

        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }

    Ok(())
}

/// Bring a mod name to the canonical `Name_99…9_P` form.
///
/// An existing 9-suffix is kept when it is already at least `min_nines` long —
/// that suffix is a load priority the user chose, so normalizing must never
/// shorten it. Anything else gets exactly `min_nines`.
pub fn normalize_mod_base_name(name: &str, min_nines: usize) -> String {
    let (has_bang, clean_base, nines) = split_mod_name(name);
    let nines = nines.unwrap_or(0).max(min_nines);

    format!(
        "{}{}_{}_P",
        if has_bang { "!" } else { "" },
        clean_base,
        "9".repeat(nines)
    )
}

pub fn record_installed_tags(base_name: &str, tags: &Vec<String>) {
    if tags.is_empty() {
        return;
    }
    let cfg_dir = crate::app_dir(); // repakxtra: one data folder for every path
    let _ = fs::create_dir_all(&cfg_dir);
    let mut path = cfg_dir.clone();
    path.push("pending_custom_tags.json");

    let mut map: BTreeMap<String, Vec<String>> = if path.exists() {
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, Vec<String>>>(&s).ok())
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let entry = map.entry(base_name.to_string()).or_default();
    for t in tags {
        if !entry.contains(t) {
            entry.push(t.clone());
        }
    }
    entry.sort();
    entry.dedup();
    let _ = fs::write(&path, serde_json::to_string_pretty(&map).unwrap());
}

/// Result of installing a single mod, used to report per-mod success/failure to the UI.
#[derive(Debug, Clone)]
pub struct ModInstallResult {
    pub mod_name: String,
    /// repakxtra: the file or archive it came from, so the frontend can name a failed mod whatever its output name became
    pub source: std::path::PathBuf,
    /// repakxtra: the name the install card asked for, before the priority suffix or a Keep both number: the row's key
    pub requested: String,
    pub success: bool,
    pub error: Option<String>,
}

pub fn install_mods_in_viewport(
    mods: &mut [InstallableMod],
    mod_directory: &Path,
    installed_mods_ptr: &AtomicI32,
    stop_thread: &AtomicBool,
) -> Vec<ModInstallResult> {
    let mut results: Vec<ModInstallResult> = Vec::with_capacity(mods.len());

    for installable_mod in mods.iter_mut() {
        let requested = installable_mod.mod_name.clone(); // repakxtra: before normalize_mod_base_name and free_name
        let source = installable_mod.mod_path.clone(); // repakxtra: its files keep when it was made (xtra_made.rs)
        if !installable_mod.enabled {
            // Nothing is written, but keep the name canonical for the UI.
            installable_mod.mod_name =
                normalize_mod_base_name(&installable_mod.mod_name, BASE_MOD_NINES);
            continue;
        }

        if stop_thread.load(Ordering::SeqCst) {
            warn!("Stopping thread");
            break;
        }

        // Determine the actual output directory (base + subfolder if specified)
        let output_directory = if installable_mod.install_subfolder.is_empty() {
            mod_directory.to_path_buf()
        } else {
            let subfolder_path = mod_directory.join(&installable_mod.install_subfolder);
            // Create the subfolder if it doesn't exist
            if !subfolder_path.exists() {
                if let Err(e) = fs::create_dir_all(&subfolder_path) {
                    let msg = format!("Failed to create subfolder '{}': {}", installable_mod.install_subfolder, e);
                    error!("{}", msg);
                    results.push(ModInstallResult { mod_name: installable_mod.mod_name.clone(), source: installable_mod.source.clone(), requested: requested.clone(), success: false, error: Some(msg) });
                    continue;
                }
                info!("Created install subfolder: {}", subfolder_path.display());
            }
            subfolder_path
        };

        // Ensure naming suffix consistency up-front for all flows.
        //
        // A fresh install gets the baseline priority (a longer 9-suffix only when the incoming name carries it). A
        // reinstall keeps the installed copy's exact priority and Special (!), Unranked too, so it overwrites that file
        // instead of landing beside it as a second entry (install_name). Every flow below uses this name as it is.
        if !installable_mod.keep_exact_name {
            installable_mod.mod_name = install_name(&output_directory, &installable_mod.mod_name);
        }
        // repakxtra: never over a mod already installed under this name (the install from the Library)
        if installable_mod.keep_both {
            installable_mod.mod_name = free_name(&output_directory, &installable_mod.mod_name);
        }

        // Debug logging for install path tracing
        crate::install_mod::write_install_debug(&format!(
            "=== Installing mod: name={}, iostore={}, repak={}, is_dir={}, mod_path={}, mod_path_exists={}",
            installable_mod.mod_name, installable_mod.iostore, installable_mod.repak, 
            installable_mod.is_dir, installable_mod.mod_path.display(), installable_mod.mod_path.exists()
        ));

        if installable_mod.iostore {
            crate::install_mod::write_install_debug("  -> Taking IOSTORE COPY path");
            // copy the iostore files
            let pak_path = installable_mod.mod_path.with_extension("pak");
            let utoc_path = installable_mod.mod_path.with_extension("utoc");
            let ucas_path = installable_mod.mod_path.with_extension("ucas");

            // Ensure output names follow suffix rule
            let base = installable_mod.mod_name.clone(); // repakxtra: already its install name (install_name)

            // Clean up any existing variants before installing
            if let Err(msg) = ensure_mod_not_locked(&output_directory, &base) {
                error!("Install aborted: {}", msg);
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(msg),
                });
                continue;
            }
            // repakxtra: installing a mod from where it is already installed would clean up (delete) its own files first
            let same = |a: &Path, b: &Path| b.exists() && fs::canonicalize(a).ok() == fs::canonicalize(b).ok();
            if [(&pak_path, "pak"), (&utoc_path, "utoc"), (&ucas_path, "ucas")].iter().any(|(src, x)| same(src, &output_directory.join(format!("{}.{}", base, x)))) {
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some("This mod is already installed in that folder".to_string()),
                });
                continue;
            }
            let dests = vec![
                (pak_path, format!("{}.pak", base)),
                (utoc_path, format!("{}.utoc", base)),
                (ucas_path, format!("{}.ucas", base)),
            ];

            let mut copy_errors: Vec<String> = Vec::new();
            let staged = install_staged_guarded(&output_directory, &base, &source, &installable_mod.replaces.clone(), installable_mod.install_off, installable_mod.guard.as_ref(), |staging| {
                for (src, dest_name) in dests {
                    crate::install_mod::write_install_debug(&format!(
                        "  Copying {} -> {}",
                        src.display(),
                        dest_name
                    ));
                    if let Err(e) = std::fs::copy(&src, staging.join(&dest_name)) {
                        error!("Unable to copy file {:?}: {:?}", src, e);
                        crate::install_mod::write_install_debug(&format!("  ERROR copying: {}", e));
                        copy_errors.push(format!("copy {}: {}", src.display(), e));
                    }
                }
                if copy_errors.is_empty() { Ok(()) } else { Err(copy_errors.join("; ")) }
            });
            if let Err(e) = staged {
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(e),
                });
                continue;
            }
            // Record tags for pickup by main app
            record_installed_tags(&base, &installable_mod.custom_tags);
            if copy_errors.is_empty() {
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: true,
                    error: None,
                });
            } else {
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(copy_errors.join("; ")),
                });
            }
            continue;
        }

        if installable_mod.repak {
            crate::install_mod::write_install_debug(
                "  -> Taking REPAK path (direct PAK -> IoStore)",
            );
            // Clean up any existing variants before installing
            let base = installable_mod.mod_name.clone(); // repakxtra: already its install name (install_name)
            if let Err(msg) = ensure_mod_not_locked(&output_directory, &base) {
                error!("Install aborted: {}", msg);
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(msg),
                });
                continue;
            }
            // Use optimized path: UAssetTool extracts PAK internally, no Rust-side temp dir
            let staged = install_staged_guarded(&output_directory, &base, &source, &installable_mod.replaces.clone(), installable_mod.install_off, installable_mod.guard.as_ref(), |staging| {
                pak_files::create_repak_from_pak_fast(installable_mod, staging.to_path_buf(), installed_mods_ptr)
            });
            match staged {
                Err(e) => {
                    error!("Failed to create repak from pak: {}", e);
                    crate::install_mod::write_install_debug(&format!("  ERROR repak: {}", e));
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: false,
                        error: Some(e),
                    });
                }
                Ok(_) => {
                    let base = installable_mod.mod_name.clone();
                    record_installed_tags(&base, &installable_mod.custom_tags);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: true,
                        error: None,
                    });
                }
            }
            continue;
        }

        // This shit shouldnt even be possible why do I still have this in the codebase???
        if !installable_mod.repak && !installable_mod.is_dir {
            // just move files to the correct location
            info!(
                "Copying mod instead of repacking: {}",
                installable_mod.mod_name
            );
            let base = installable_mod.mod_name.clone(); // repakxtra: already its install name (install_name)

            let dest = output_directory.join(format!("{}.pak", &base));
            let src = installable_mod.mod_path.clone();
            let file_name = format!("{}.pak", &base);
            match install_staged_guarded(&output_directory, &base, &source, &installable_mod.replaces.clone(), installable_mod.install_off, installable_mod.guard.as_ref(), |staging| {
                std::fs::copy(&src, staging.join(&file_name)).map(|_| ()).map_err(|e| e.to_string())
            }) {
                Ok(_) => {
                    record_installed_tags(&base, &installable_mod.custom_tags);
                    installed_mods_ptr.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: true,
                        error: None,
                    });
                }
                Err(e) => {
                    let msg = format!("Failed to copy PAK to {}: {}", dest.display(), e);
                    error!("{}", msg);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: false,
                        error: Some(msg),
                    });
                }
            }
            continue;
        }

        if installable_mod.is_dir {
            // Clean up any existing variants before installing
            let base = installable_mod.mod_name.clone(); // repakxtra: already its install name (install_name)
            if let Err(msg) = ensure_mod_not_locked(&output_directory, &base) {
                error!("Install aborted: {}", msg);
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(msg),
                });
                continue;
            }
            // Copy source directory to temp dir to avoid modifying original files
            let temp_dir = match tempfile::tempdir() {
                Ok(dir) => dir,
                Err(e) => {
                    let msg = format!("Failed to create temp directory: {}", e);
                    error!("{}", msg);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: false,
                        error: Some(msg),
                    });
                    continue;
                }
            };
            let temp_path = temp_dir.path().to_path_buf();

            // Copy all files from source to temp
            let source_path = PathBuf::from(&installable_mod.mod_path);
            if let Err(e) = copy_dir_recursive(&source_path, &temp_path) {
                let msg = format!("Failed to copy mod files to temp directory: {}", e);
                error!("{}", msg);
                results.push(ModInstallResult {
                    mod_name: installable_mod.mod_name.clone(),
                    source: installable_mod.source.clone(),
                    requested: requested.clone(),
                    success: false,
                    error: Some(msg),
                });
                continue;
            }
            info!("Copied mod files to temp directory for processing");

            let res = install_staged_guarded(&output_directory, &base, &source, &installable_mod.replaces.clone(), installable_mod.install_off, installable_mod.guard.as_ref(), |staging| {
                convert_to_iostore_directory(installable_mod, staging.to_path_buf(), temp_path, installed_mods_ptr)
            });
            // temp_dir is automatically cleaned up when it goes out of scope
            match res {
                Err(e) => {
                    error!("Failed to create repak from directory: {}", e);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: false,
                        error: Some(e),
                    });
                }
                Ok(_) => {
                    info!("Installed mod: {}", installable_mod.mod_name);
                    results.push(ModInstallResult {
                        mod_name: installable_mod.mod_name.clone(),
                        source: installable_mod.source.clone(),
                        requested: requested.clone(),
                        success: true,
                        error: None,
                    });
                }
            }
        }
    }
    // set i32 to -255 magic value to indicate mod installation is done
    AtomicI32::store(installed_mods_ptr, -255, Ordering::SeqCst);
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guarded_update_checks_its_copy_again_at_the_swap() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A_9999999_P.pak");
        let other = d.path().join("A_99999999_P.pak");
        fs::write(&a, b"a").unwrap();
        fs::write(&other, b"other").unwrap();
        let guard = crate::xtra_copy::Guard::new(&a, crate::xtra_copy::copy_stamp(&a).unwrap()).unwrap();
        let replace = |change| install_staged_guarded(d.path(), "A_9999999_P", d.path(), &[], false, Some(&guard), |s| {
            if change {
                fs::rename(&a, d.path().join("mine.pak")).unwrap();
                fs::write(&a, b"b").unwrap();
            }
            fs::write(s.join("A_9999999_P.pak"), b"new").unwrap();
            Ok(())
        });
        assert!(replace(true).is_err());
        assert_eq!(fs::read(&a).unwrap(), b"b");
        fs::remove_file(&a).unwrap();
        fs::rename(d.path().join("mine.pak"), &a).unwrap();
        replace(false).unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"new");
        assert_eq!(fs::read(&other).unwrap(), b"other");
    }

    #[test]
    fn an_update_replaces_the_old_version_whole_in_any_folder() {
        for sub in ["", "Sub", "Sub/Deep"] {
            for off in [false, true] {
                for name in ["A_9999999_P", "B_9999999_P"] {
                    let d = tempfile::tempdir().unwrap();
                    // as update_mod joins it: the folder id has forward slashes, the Library's path does not
                    let out = if sub.is_empty() { d.path().to_path_buf() } else { d.path().join(sub) };
                    let lib = sub.split('/').filter(|s| !s.is_empty()).fold(d.path().to_path_buf(), |p, s| p.join(s));
                    fs::create_dir_all(&lib).unwrap();
                    let main = if off { "bak_repak" } else { "pak" };
                    let old: Vec<PathBuf> = [main, "utoc", "ucas"].iter().map(|x| lib.join(format!("A_9999999_P.{x}"))).collect();
                    old.iter().for_each(|p| fs::write(p, "old").unwrap());
                    install_staged_as(&out, name, d.path(), &old, off, |s| {
                        ["pak", "utoc", "ucas"].iter().for_each(|x| fs::write(s.join(format!("{name}.{x}")), "new").unwrap());
                        Ok(())
                    }).unwrap_or_else(|e| panic!("{sub} {off} {name}: {e}"));
                    let mut left: Vec<String> = fs::read_dir(&lib).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
                    left.sort();
                    assert_eq!(left, [format!("{name}.{main}"), format!("{name}.ucas"), format!("{name}.utoc")], "{sub} {off}");
                    assert!(left.iter().all(|n| fs::read(lib.join(n)).unwrap() == b"new"));
                }
            }
        }
    }

    #[test]
    fn normalize_appends_baseline_suffix() {
        assert_eq!(
            normalize_mod_base_name("CoolMod", BASE_MOD_NINES),
            "CoolMod_9999999_P"
        );
        assert_eq!(
            normalize_mod_base_name("CoolMod_P", BASE_MOD_NINES),
            "CoolMod_9999999_P"
        );
    }

    #[test]
    fn normalize_is_idempotent_and_keeps_user_priority() {
        // Re-normalizing must not grow the suffix — that was the batch-install bug.
        let once = normalize_mod_base_name("CoolMod", BASE_MOD_NINES);
        let twice = normalize_mod_base_name(&once, BASE_MOD_NINES);
        assert_eq!(once, twice);

        // A longer suffix is a priority the user set; never shorten it.
        assert_eq!(
            normalize_mod_base_name("CoolMod_999999999_P", BASE_MOD_NINES),
            "CoolMod_999999999_P"
        );
        // A shorter one is not a valid priority, so it is raised to the baseline.
        assert_eq!(
            normalize_mod_base_name("CoolMod_99_P", BASE_MOD_NINES),
            "CoolMod_9999999_P"
        );
    }

    #[test]
    fn normalize_preserves_priority_zero_marker() {
        assert_eq!(
            normalize_mod_base_name("!CoolMod_9999999_P", BASE_MOD_NINES),
            "!CoolMod_9999999_P"
        );
    }

    #[test]
    fn normalize_ignores_non_nine_digits() {
        assert_eq!(
            normalize_mod_base_name("Mod_v2", BASE_MOD_NINES),
            "Mod_v2_9999999_P"
        );
        assert_eq!(
            normalize_mod_base_name("Mod_129", BASE_MOD_NINES),
            "Mod_129_9999999_P"
        );
    }

    #[test]
    fn split_reads_the_priority_suffix() {
        assert_eq!(
            split_mod_name("!Foo_99999999_P"),
            (true, "Foo".to_string(), Some(8))
        );
        assert_eq!(split_mod_name("Foo"), (false, "Foo".to_string(), None));
    }

    #[test]
    fn installed_stem_peels_stacked_extensions() {
        assert_eq!(
            installed_stem("Foo_9999999_P.utoc.bak_repak").as_deref(),
            Some("Foo_9999999_P")
        );
        assert_eq!(
            installed_stem("Foo_9999999_P.pak_disabled").as_deref(),
            Some("Foo_9999999_P")
        );
        // Not an installed mod artifact.
        assert_eq!(installed_stem("notes.txt"), None);
    }

    #[test]
    fn existing_install_finds_highest_installed_priority() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Foo_99999999_P.pak"), b"x").unwrap();
        fs::write(dir.path().join("Foo_99999999_P.utoc"), b"x").unwrap();
        fs::write(dir.path().join("Bar_9999999_P.pak"), b"x").unwrap();
        fs::write(dir.path().join("Qux_P.pak"), b"x").unwrap();

        assert_eq!(existing_install(dir.path(), "Foo"), Some((false, Some(8))));
        assert_eq!(existing_install(dir.path(), "Bar"), Some((false, Some(7))));
        assert_eq!(existing_install(dir.path(), "Baz"), None);
        assert_eq!(existing_install(dir.path(), "Qux"), None, "Qux_P is not an Unranked Qux");
    }

    #[test]
    fn a_reinstall_keeps_priority_and_special_and_a_fresh_one_gets_the_baseline() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["Plain.pak", "Plain.utoc", "Two_99999999_P.bak_repak", "!Bang_999999999_P.pak", "!Off.pak.bak_repak"] {
            fs::write(dir.path().join(f), b"x").unwrap();
        }
        assert_eq!(install_name(dir.path(), "Plain"), "Plain", "an Unranked mod stays Unranked");
        assert_eq!(install_name(dir.path(), "Two_P"), "Two_99999999_P", "priority 2 stays 2, off or on");
        assert_eq!(install_name(dir.path(), "Bang"), "!Bang_999999999_P", "Special (!) and priority 3 stay");
        assert_eq!(install_name(dir.path(), "Off_9999999_P"), "!Off", "an Unranked ! mod keeps both");
        assert_eq!(install_name(dir.path(), "New"), "New_9999999_P", "a fresh install is priority 1, no !");
        assert_eq!(install_name(dir.path(), "New_99999999_P"), "New_99999999_P", "a fresh install keeps the priority its name carries");
        assert!(existing_mod_variants(dir.path(), "Plain").contains(&dir.path().join("Plain.pak")), "the Unranked copy is the one replaced");

        let d2 = tempfile::tempdir().unwrap();
        let off = d2.path().join("Foo.pak.bak_repak");
        fs::write(&off, b"old").unwrap();
        assert_eq!(install_name(d2.path(), "Foo"), "Foo", "off .pak.bak_repak Unranked copy keeps its name");
        assert!(existing_mod_variants(d2.path(), "Foo").contains(&off), "exact-name discovery includes .pak.bak_repak");
        let r = install_staged(d2.path(), "Foo", d2.path(), |staging| {
            fs::write(staging.join("Foo.pak"), b"new").unwrap();
            Ok(())
        });
        assert!(r.is_ok());
        assert!(d2.path().join("Foo.pak").exists() && !off.exists(), "reinstalling replaces the disabled .pak.bak_repak copy");
    }

    #[test]
    fn variants_list_other_priority_suffixes_of_same_mod() {
        let dir = tempfile::tempdir().unwrap();
        let stale = dir.path().join("Foo_99999999_P.pak");
        let stale_utoc = dir.path().join("Foo_99999999_P.utoc");
        let other = dir.path().join("FooBar_9999999_P.pak");
        fs::write(&stale, b"x").unwrap();
        fs::write(&stale_utoc, b"x").unwrap();
        fs::write(&other, b"x").unwrap();

        let found = existing_mod_variants(dir.path(), "Foo_9999999_P");

        assert!(found.contains(&stale), "stale duplicate is replaced");
        assert!(found.contains(&stale_utoc), "stale companion is replaced");
        assert!(!found.contains(&other), "a different mod must be left alone");
        assert!(stale.exists(), "listing never deletes");
    }

    #[test]
    fn a_name_already_installed_gets_the_next_number() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_name(dir.path(), "Foo_9999999_P"), "Foo_9999999_P", "nothing there: its own name");
        fs::write(dir.path().join("Foo_9999999_P.bak_repak"), b"x").unwrap();
        assert_eq!(free_name(dir.path(), "Foo_9999999_P"), "Foo (1)_9999999_P", "an off copy holds the name too");
        fs::write(dir.path().join("Foo (1)_9999999_P.pak"), b"x").unwrap();
        assert_eq!(free_name(dir.path(), "Foo_9999999_P"), "Foo (2)_9999999_P");
        assert_eq!(free_name(dir.path(), "Foo (1)_9999999_P"), "Foo (2)_9999999_P", "a copy's own number counts on");
        fs::write(dir.path().join("!Bar_99999999_P.utoc"), b"x").unwrap();
        assert_eq!(free_name(dir.path(), "!Bar_9999999_P"), "!Bar (1)_9999999_P", "another priority holds it, the ! stays");
        fs::write(dir.path().join("Baz_BROKEN_9999999_P.bak_repak"), b"x").unwrap();
        assert_eq!(free_name(dir.path(), "Baz_9999999_P"), "Baz (1)_9999999_P", "the Mod Updater's kept original holds it");
    }

    #[test]
    fn a_new_version_replaces_the_mod_updaters_copies_of_it_too() {
        let dir = tempfile::tempdir().unwrap();
        let files = ["Foo_BROKEN_9999999_P.bak_repak", "Foo_BROKEN_9999999_P.utoc", "Foo_ORIGINAL_9999999_P.bak_repak", "Foo_PARTIAL_9999999_P.pak", "Foo_UPDATED_9999999_P.pak", "FooBar_BROKEN_9999999_P.pak"];
        for f in files {
            fs::write(dir.path().join(f), b"x").unwrap();
        }
        let found = existing_mod_variants(dir.path(), "Foo_9999999_P");
        for f in &files[..5] {
            assert!(found.contains(&dir.path().join(f)), "{f}");
        }
        assert!(!found.contains(&dir.path().join("FooBar_BROKEN_9999999_P.pak")), "another mod's copies stay");
    }

    #[test]
    fn a_failed_build_leaves_the_installed_mod_and_no_staging() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("Foo_9999999_P.pak");
        fs::write(&old, b"old").unwrap();
        let r = install_staged(dir.path(), "Foo_9999999_P", dir.path(), |staging| {
            fs::write(staging.join("Foo_9999999_P.pak"), b"half").unwrap();
            Err("conversion failed".to_string())
        });
        assert!(r.is_err());
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "staging folder removed");
    }
}
