//! UAsset detection using UAssetAPI (via UAssetTool)
//!
//! All detection is done via UAssetAPI - no heuristic fallbacks.
//! If UAssetAPI fails (e.g., missing USMAP), detection returns false.
//!
//! Uses the global UAssetToolkit singleton for optimal performance -
//! the UAssetTool process is started once and reused for all operations.

use log::info;
use uasset_toolkit::get_global_toolkit;

/// Detects SKELETAL mesh files using UAssetAPI batch detection
/// Async version for use in Tauri commands
pub async fn detect_mesh_files_async(mod_contents: &[String]) -> bool {
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();
    info!(
        "[Detection] Scanning {} uasset files for SkeletalMesh",
        uasset_files.len()
    );

    if uasset_files.is_empty() {
        return false;
    }

    // Use global UAssetToolkit singleton for batch detection
    match get_global_toolkit() {
        Ok(toolkit) => {
            info!("[Detection] Using global UAssetToolkit singleton");
            info!(
                "[Detection] Passing {} files to UAssetAPI batch_detect_skeletal_mesh",
                uasset_files.len()
            );

            // Log first few files being checked
            for (i, file) in uasset_files.iter().take(3).enumerate() {
                info!("[Detection] UAssetAPI checking file {}: {}", i + 1, file);
            }

            info!("[Detection] Calling batch_detect_skeletal_mesh...");
            match toolkit.batch_detect_skeletal_mesh(&uasset_files) {
                Ok(true) => {
                    info!("[Detection] ✓ FOUND SkeletalMesh (UAssetAPI returned true)");
                    return true;
                }
                Ok(false) => {
                    info!("[Detection] ✗ No SkeletalMesh found (UAssetAPI returned false)");
                    info!("[Detection] This means UAssetAPI checked the files but didn't identify any as SkeletalMesh");
                    return false;
                }
                Err(e) => {
                    info!("[Detection] ✗ UAssetAPI batch detection error: {}", e);
                    info!("[Detection] This may indicate USMAP issues or file read errors");
                }
            }
        }
        Err(e) => {
            info!("[Detection] ✗ Failed to get global UAssetToolkit: {}", e);
            info!("[Detection] UAssetAPI unavailable - cannot detect SkeletalMesh");
        }
    }

    false
}

/// Detects texture files that need the texture fix (Texture2D with .ubulk companion)
/// Uses UAssetAPI to find Texture2D assets, then checks if they have a matching .ubulk file
/// Async version for use in Tauri commands
pub async fn detect_texture_files_async(mod_contents: &[String]) -> bool {
    info!(
        "[Detection] Texture detection received {} files to check",
        mod_contents.len()
    );

    // Collect all .ubulk file stems (without extension) for quick lookup
    let ubulk_stems: std::collections::HashSet<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".ubulk"))
        .filter_map(|f| {
            std::path::Path::new(f)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
        })
        .collect();

    info!(
        "[Detection] Found {} .ubulk files in input",
        ubulk_stems.len()
    );

    if ubulk_stems.is_empty() {
        info!("[Detection] No .ubulk files found - texture fix NOT needed");
        return false;
    }

    // Get all .uasset files
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();

    info!(
        "[Detection] Scanning {} uasset files for Texture2D with matching .ubulk",
        uasset_files.len()
    );

    if uasset_files.is_empty() {
        return false;
    }

    // Filter to only uassets that have matching .ubulk files
    let uasset_files_with_ubulk: Vec<String> = uasset_files
        .iter()
        .filter(|f| {
            std::path::Path::new(f)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| ubulk_stems.contains(&s.to_lowercase()))
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    if uasset_files_with_ubulk.is_empty() {
        info!("[Detection] No .uasset files have matching .ubulk files");
        return false;
    }

    info!(
        "[Detection] Found {} uassets with matching .ubulk, batch checking for Texture2D",
        uasset_files_with_ubulk.len()
    );

    // Use global UAssetToolkit singleton with TRUE batch detection (all files in ONE request)
    match get_global_toolkit() {
        Ok(toolkit) => {
            info!("[Detection] Using global UAssetToolkit singleton");

            // Batch check all candidates at once - if any is a texture, we need the fix
            match toolkit.batch_detect_texture(&uasset_files_with_ubulk) {
                Ok(true) => {
                    info!("[Detection] FOUND Texture2D with matching .ubulk - texture fix ENABLED");
                    return true;
                }
                Ok(false) => {
                    info!("[Detection] No Texture2D with matching .ubulk found");
                    return false;
                }
                Err(e) => {
                    info!("[Detection] Error batch checking textures: {}", e);
                }
            }
        }
        Err(e) => {
            info!("[Detection] Failed to get global UAssetToolkit: {}", e);
            info!("[Detection] UAssetAPI unavailable - cannot detect Texture2D");
        }
    }

    false
}

/// Writes to the log whether loose files hold a texture with a .ubulk. No answer reads it, so with native-first on nothing is asked.
pub async fn log_textures(files: &[String], what: &str, log: impl Fn(String)) {
    if crate::xtra_native_route::enabled() {
        return;
    }
    log("[Detection] Checking for textures with .ubulk (mesh fixes automatic)...".into());
    let found = detect_texture_files_async(files).await;
    log(format!("[Detection] Texture result: {found}"));
    let summary = format!("[Detection] {what} results: texture={found} (mesh fixes automatic)");
    info!("{summary}");
    log(summary);
}

/// The same for a .pak whose list is `files`: the tool reads files on disk, so the whole .pak is unpacked for it.
pub async fn log_pak_textures(pak: &std::path::Path, files: &[String], what: &str, log: impl Fn(String)) {
    if crate::xtra_native_route::enabled() {
        return;
    }
    log("[Detection] Extracting files from PAK for analysis...".into());
    let mut unpacked: Vec<String> = Vec::new();
    let temp = tempfile::tempdir().ok();
    if let Some(temp) = &temp {
        let _ = crate::xtra_extract::extract_pak_all(
            pak.to_str().unwrap_or_default(),
            temp.path().to_str().unwrap_or_default(),
            Some(crate::install_mod::AES_KEY_HEX),
        );
        unpacked.extend(walkdir::WalkDir::new(temp.path()).into_iter().filter_map(Result::ok).filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?.to_lowercase();
            let wanted = p.extension()? == "uasset" && ["sk_", "sm_", "t_"].iter().any(|s| name.starts_with(s));
            wanted.then(|| p.to_string_lossy().into_owned())
        }));
        log(format!("[Detection] Extracted {} uasset files for UAssetAPI", unpacked.len()));
    }
    if !unpacked.is_empty() && files.iter().any(|f| f.to_lowercase().ends_with(".ubulk")) {
        unpacked.push("dummy.ubulk".into());
    }
    log_textures(&unpacked, what, log).await;
}

/// Detects Static Mesh files using UAssetAPI batch detection
/// Async version for use in Tauri commands
pub async fn detect_static_mesh_files_async(mod_contents: &[String]) -> bool {
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();
    info!(
        "[Detection] Scanning {} uasset files for StaticMesh",
        uasset_files.len()
    );

    if uasset_files.is_empty() {
        return false;
    }

    // Use global UAssetToolkit singleton for batch detection
    match get_global_toolkit() {
        Ok(toolkit) => {
            info!("[Detection] Using global UAssetToolkit singleton");
            info!("[Detection] Using UAssetAPI batch detection for StaticMesh");
            match toolkit.batch_detect_static_mesh(&uasset_files) {
                Ok(true) => {
                    info!("[Detection] FOUND StaticMesh (UAssetAPI)");
                    return true;
                }
                Ok(false) => {
                    info!("[Detection] No StaticMesh found (UAssetAPI)");
                    return false;
                }
                Err(e) => {
                    info!("[Detection] UAssetAPI batch detection error: {}", e);
                    info!("[Detection] This may indicate USMAP issues or file read errors");
                }
            }
        }
        Err(e) => {
            info!("[Detection] Failed to get global UAssetToolkit: {}", e);
            info!("[Detection] UAssetAPI unavailable - cannot detect StaticMesh");
        }
    }

    false
}

/// Detects Blueprint files using UAssetAPI batch detection
/// Async version for use in Tauri commands
#[allow(dead_code)]
pub async fn detect_blueprint_files_async(mod_contents: &[String]) -> bool {
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();
    info!(
        "[Detection] Scanning {} uasset files for Blueprint",
        uasset_files.len()
    );

    if uasset_files.is_empty() {
        return false;
    }

    // Use global UAssetToolkit singleton for batch detection
    if let Ok(toolkit) = get_global_toolkit() {
        info!("[Detection] Using global UAssetToolkit singleton for Blueprint");
        match toolkit.batch_detect_blueprint(&uasset_files) {
            Ok(true) => {
                info!("[Detection] FOUND Blueprint (UAssetAPI)");
                return true;
            }
            Ok(false) => {
                info!("[Detection] No Blueprint found (UAssetAPI)");
                return false;
            }
            Err(e) => {
                info!("[Detection] UAssetAPI error (check USMAP config): {}", e);
            }
        }
    } else {
        info!("[Detection] UAssetAPI unavailable - cannot detect Blueprint");
    }

    false
}

/// Detects SKELETAL mesh files using UAssetAPI
/// Sync version for use in install_mod.rs
pub fn detect_mesh_files(mod_contents: &[String]) -> bool {
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();

    if uasset_files.is_empty() {
        return false;
    }

    // Use global singleton with TRUE batch detection (all files in ONE request)
    match uasset_toolkit::get_global_toolkit() {
        Ok(toolkit) => match toolkit.batch_detect_skeletal_mesh(&uasset_files) {
            Ok(result) => result,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// Detects texture files that need the texture fix (Texture2D with .ubulk companion)
/// Uses UAssetAPI to find Texture2D assets, then checks if they have a matching .ubulk file
/// Sync version for use in install_mod.rs
pub fn detect_texture_files(mod_contents: &[String]) -> bool {
    // Collect all .ubulk file stems (without extension) for quick lookup
    let ubulk_stems: std::collections::HashSet<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".ubulk"))
        .filter_map(|f| {
            std::path::Path::new(f)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
        })
        .collect();

    if ubulk_stems.is_empty() {
        return false;
    }

    // Filter to only uassets that have matching .ubulk files
    let uasset_files_with_ubulk: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .filter(|f| {
            std::path::Path::new(f)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| ubulk_stems.contains(&s.to_lowercase()))
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    if uasset_files_with_ubulk.is_empty() {
        return false;
    }

    // Use global singleton with TRUE batch detection (all candidates in ONE request)
    match uasset_toolkit::get_global_toolkit() {
        Ok(toolkit) => match toolkit.batch_detect_texture(&uasset_files_with_ubulk) {
            Ok(result) => result,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// Detects Static Mesh files using UAssetAPI
/// Sync version for use in install_mod.rs
pub fn detect_static_mesh_files(mod_contents: &[String]) -> bool {
    let uasset_files: Vec<String> = mod_contents
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".uasset"))
        .cloned()
        .collect();

    if uasset_files.is_empty() {
        return false;
    }

    // Use global singleton with TRUE batch detection (all files in ONE request)
    match uasset_toolkit::get_global_toolkit() {
        Ok(toolkit) => match toolkit.batch_detect_static_mesh(&uasset_files) {
            Ok(result) => result,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(pak: Option<&std::path::Path>, files: &[String]) -> Vec<String> {
        let seen = std::cell::RefCell::new(Vec::new());
        let log = |l| seen.borrow_mut().push(l);
        let rt = tokio::runtime::Runtime::new().unwrap();
        match pak {
            Some(pak) => rt.block_on(log_pak_textures(pak, files, "PAK file", log)),
            None => rt.block_on(log_textures(files, "Directory", log)),
        }
        seen.into_inner()
    }

    /// With native-first on a drop unpacks nothing and asks nothing, off it still writes the tool's answer to the log.
    #[test]
    fn a_drop_looks_for_textures_only_with_native_first_off() {
        let on = crate::xtra_native_route::enabled();
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(lines(Some(&dir.path().join("none.pak")), &[]).is_empty(), on);
        assert_eq!(lines(None, &["a/T_A.uasset".into()]).is_empty(), on);
    }

    /// DROP_BENCH: legacy .pak files and loose folders, split by |. Alternates today's route and ours over everything the dialog waits for.
    #[test]
    #[ignore = "times real mods"]
    fn drop_bench() {
        let Ok(list) = std::env::var("DROP_BENCH") else { return };
        for p in list.split('|').map(std::path::Path::new) {
            let mut took = [Vec::new(), Vec::new()];
            let mut answers = Vec::new();
            for i in 0..12 {
                std::env::set_var(crate::xtra_native_route::SWITCH, (i % 2).to_string());
                let t = std::time::Instant::now();
                let files = if p.is_dir() {
                    walkdir::WalkDir::new(p).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.path().to_string_lossy().into_owned()).collect()
                } else {
                    crate::xtra_details_direct::pak_names(p).unwrap()
                };
                let kind = crate::utils::get_pak_characteristics_detailed(files.clone()).mod_type;
                lines((!p.is_dir()).then_some(p), &files);
                took[i % 2].push(t.elapsed().as_secs_f64() * 1000.0);
                answers.push((kind, files));
            }
            assert!(answers.windows(2).all(|w| w[0] == w[1]), "the same answer both ways");
            for (what, t) in ["today", "ours"].iter().zip(&mut took) {
                println!("{} {what}: first {:.1} ms", p.file_name().unwrap().to_string_lossy(), t.remove(0));
                t.sort_by(f64::total_cmp);
                println!("  then median {:.1} ms, {:.1} to {:.1}, {} files, {}", t[t.len() / 2], t[0], t[t.len() - 1], answers[0].1.len(), answers[0].0);
            }
        }
    }
}
