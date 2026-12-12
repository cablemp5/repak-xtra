//! VFX Updater - Tauri Commands
//!
//! Exposes VFX pipeline operations to the frontend via Tauri IPC.

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, Window};

use super::file_ops::{
    cleanup_vfx_temp_directories, create_step_directory, get_uasset_tool_path, get_vfx_temp_base,
    list_json_files,
};
use super::logging::{close_vfx_log, init_vfx_log, vfx_error, vfx_info, vfx_warn};
use super::models::{AssetClassInfo, VfxPipelineResult, VfxSettings, VfxTempDirectories};
use super::pipeline::{
    cleanup_pipeline, create_pipeline_directories,
    detect_asset_class as pipeline_detect_asset_class, step_convert_json_to_uassets,
    step_convert_mod_to_json, step_extract_mod_assets, step_extract_vanilla_assets,
    step_pack_to_iostore,
};
use super::progress::TauriVfxProgressSink;
use super::uasset_tool::{
    close_vfx_uat_session, ensure_vfx_uat_session, find_raw_assets, reconvert_uassets_to_json,
};
use serde::Serialize;

/// App data directory matching the rest of the app
fn vfx_app_dir() -> PathBuf {
    crate::app_dir() // repakxtra: one data folder for every path
}

// ============================================================================
// Session Management
// ============================================================================

#[tauri::command]
pub async fn vfx_start_session(app: AppHandle) -> Result<(), String> {
    // Initialize logging
    let app_data_dir = vfx_app_dir();
    let _ = std::fs::create_dir_all(&app_data_dir);
    let _ = init_vfx_log(&app_data_dir);

    let tool_path = get_uasset_tool_path(&app)?;
    ensure_vfx_uat_session(&tool_path).await?;
    vfx_info("VFX session started");
    Ok(())
}

#[tauri::command]
pub async fn vfx_stop_session() -> Result<(), String> {
    vfx_info("Stopping VFX session");
    close_vfx_uat_session().await;
    close_vfx_log();
    Ok(())
}

// ============================================================================
// Pipeline Steps
// ============================================================================

#[tauri::command]
pub async fn vfx_extract_mod_assets(
    window: Window,
    app: AppHandle,
    game_paks: String,
    mod_path: String,
    output_dir: String,
) -> Result<Vec<String>, String> {
    crate::xtra_lock::output(std::path::Path::new(&output_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let tool_path = get_uasset_tool_path(&app)?;
    let progress = TauriVfxProgressSink::new(&window);

    step_extract_mod_assets(&tool_path, &game_paks, &mod_path, &output_dir, &progress).await
}

#[tauri::command]
pub async fn vfx_convert_uassets_to_json(
    window: Window,
    app: AppHandle,
    usmap_path: String,
    input_dir: String,
    output_dir: String,
) -> Result<Vec<String>, String> {
    crate::xtra_lock::output(std::path::Path::new(&output_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let tool_path = get_uasset_tool_path(&app)?;
    let progress = TauriVfxProgressSink::new(&window);

    step_convert_mod_to_json(&tool_path, &usmap_path, &input_dir, &output_dir, &progress).await
}

#[tauri::command]
pub async fn vfx_extract_vanilla_assets(
    window: Window,
    app: AppHandle,
    game_paks: String,
    output_dir: String,
    filter_patterns: Vec<String>,
    no_deps: Option<Vec<String>>, // repakxtra: the material instances, extracted without dependencies
) -> Result<Vec<String>, String> {
    crate::xtra_lock::output(std::path::Path::new(&output_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let tool_path = get_uasset_tool_path(&app)?;
    let progress = TauriVfxProgressSink::new(&window);

    step_extract_vanilla_assets(
        &tool_path,
        &game_paks,
        &output_dir,
        &filter_patterns,
        &no_deps.unwrap_or_default(),
        &progress,
    )
    .await
}

#[tauri::command]
pub async fn vfx_convert_json_to_uassets(
    window: Window,
    app: AppHandle,
    usmap_path: String,
    input_dir: String,
    output_dir: String,
) -> Result<Vec<String>, String> {
    crate::xtra_lock::output(std::path::Path::new(&output_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let tool_path = get_uasset_tool_path(&app)?;
    let progress = TauriVfxProgressSink::new(&window);

    step_convert_json_to_uassets(&tool_path, &usmap_path, &input_dir, &output_dir, &progress).await
}

#[tauri::command]
pub async fn vfx_pack_to_iostore(
    window: Window,
    app: AppHandle,
    usmap_path: String,
    input_dir: String,
    output_base: String,
    allowed_assets: Option<Vec<String>>,
) -> Result<String, String> {
    crate::xtra_lock::output(std::path::Path::new(&format!("{output_base}.utoc"))).map_err(crate::xtra_lock::plain)?; // repakxtra: a run's own folder, never a library mod
    let tool_path = get_uasset_tool_path(&app)?;
    let progress = TauriVfxProgressSink::new(&window);

    step_pack_to_iostore(
        &tool_path,
        &usmap_path,
        &input_dir,
        &output_base,
        allowed_assets.as_deref(),
        &progress,
    )
    .await
}

// ============================================================================
// Asset Class Detection
// ============================================================================

#[tauri::command]
pub async fn vfx_detect_asset_class(
    app: AppHandle,
    usmap_path: String,
    file_path: String,
) -> Result<AssetClassInfo, String> {
    let tool_path = get_uasset_tool_path(&app)?;
    pipeline_detect_asset_class(&tool_path, &usmap_path, &file_path).await
}

// ============================================================================
// Temp Directory Management
// ============================================================================

#[tauri::command(async)]
pub fn vfx_get_temp_dir() -> Result<String, String> {
    let base = get_vfx_temp_base()?;
    Ok(base.to_string_lossy().to_string())
}

#[tauri::command(async)]
pub fn vfx_create_step_directory(step_name: String) -> Result<String, String> {
    // repakxtra: a name, never a path out of the work folder (the step's folder is emptied)
    if !std::path::Path::new(&step_name).components().all(|c| matches!(c, std::path::Component::Normal(_))) { return Err("Invalid step name".into()) }
    let dir = create_step_directory(&step_name)?;
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command(async)]
pub fn vfx_create_pipeline_directories() -> Result<VfxTempDirectories, String> {
    create_pipeline_directories()
}

#[tauri::command]
pub async fn vfx_cleanup_temp_directories() -> Result<(), String> {
    crate::blocking(cleanup_vfx_temp_directories).await // repakxtra: off the async workers
}

#[tauri::command]
pub async fn vfx_cleanup_pipeline() -> Result<(), String> {
    crate::blocking(cleanup_pipeline).await // repakxtra: off the async workers
}

// ============================================================================
// UAssetTool Path
// ============================================================================

#[tauri::command(async)]
pub fn vfx_get_uasset_tool_path() -> Result<String, String> {
    // The tool is now an in-process NativeAOT library (loaded via the uasset_toolkit FFI),
    // not a child-process exe. Return its resolved on-disk path for the frontend.
    let lib_path = uasset_toolkit::native_library_path()
        .map_err(|e| format!("[VFX] Failed to resolve UAssetTool library: {}", e))?;

    vfx_info(&format!("UAssetTool library: {}", lib_path));
    Ok(lib_path)
}

// ============================================================================
// Asset Class Scanning
// ============================================================================

#[tauri::command]
pub async fn vfx_get_asset_classes(
    uat_path: String,
    usmap_path: String,
    uasset_paths: Vec<String>,
    window: Window,
) -> Result<std::collections::HashMap<String, String>, String> {
    use super::uasset_tool::batch_detect_asset_types;

    let progress = TauriVfxProgressSink::new(&window);
    batch_detect_asset_types(
        std::path::Path::new(&uat_path),
        &usmap_path,
        &uasset_paths,
        &progress,
    )
    .await
}

#[tauri::command]
pub fn vfx_is_updatable_class(class_name: String) -> bool {
    super::uasset_tool::is_updatable_class(&class_name)
}

#[tauri::command]
pub async fn vfx_copy_uasset_files(
    source_paths: Vec<String>,
    source_base_dir: String,
    dest_base_dir: String,
) -> Result<Vec<String>, String> {
    use std::path::{Path, PathBuf};

    crate::xtra_lock::output(Path::new(&dest_base_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let mut copied = Vec::new();

    // Normalize base dir for comparison
    let base_normalized: PathBuf = PathBuf::from(&source_base_dir).components().collect();

    for source_path in &source_paths {
        let source = Path::new(source_path);
        let source_normalized: PathBuf = source.components().collect();

        // Calculate relative path from source base (with normalized paths)
        let rel_path = source_normalized
            .strip_prefix(&base_normalized)
            .map_err(|e| {
                vfx_error(&format!(
                    "strip_prefix failed: source={}, base={}",
                    source_path, source_base_dir
                ));
                format!("[VFX] Failed to get relative path: {}", e)
            })?;

        let dest_path = Path::new(&dest_base_dir).join(rel_path);

        // Create parent directory
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("[VFX] Failed to create dir: {}", e))?;
        }

        // Copy the .uasset file
        std::fs::copy(source, &dest_path)
            .map_err(|e| format!("[VFX] Failed to copy {}: {}", source_path, e))?;

        // Copy companion files (.uexp, .ubulk, .uptnl) if they exist
        for ext in &["uexp", "ubulk", "m.ubulk", "uptnl"] {
            let companion = source.with_extension(ext); // repakxtra: one extension, so dots in the name stay
            if companion.exists() {
                let dest_companion = Path::new(&dest_base_dir).join(rel_path.with_extension(ext));
                std::fs::copy(&companion, &dest_companion).map_err(|e| format!("Could not copy {}: {e}", companion.display()))?;
            }
        }

        copied.push(dest_path.to_string_lossy().to_string());
    }

    vfx_info(&format!(
        "Copied {} non-updatable assets to output",
        copied.len()
    ));
    Ok(copied)
}

// ============================================================================
// JSON File Operations
// ============================================================================

// repakxtra: the file's bytes as the raw response, and the raw request body with its path in a header (xtra_json_bytes.rs)
#[tauri::command]
pub async fn vfx_read_json_file(path: String) -> Result<tauri::ipc::Response, String> {
    crate::xtra_json_bytes::read(path).await
}

#[tauri::command]
pub async fn vfx_write_json_file(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    crate::xtra_json_bytes::write(request).await
}

#[tauri::command]
pub async fn vfx_list_json_files(dir: String) -> Result<Vec<String>, String> {
    crate::blocking(move || list_json_files(&dir)).await // repakxtra: off the async workers
}

// ============================================================================
// Settings (VFX-specific)
// ============================================================================

#[tauri::command(async)]
pub fn vfx_get_settings(_app: AppHandle) -> Result<VfxSettings, String> {
    let settings_path = vfx_app_dir().join("vfx_settings.json");

    if settings_path.exists() {
        let content = std::fs::read_to_string(&settings_path)
            .map_err(|e| format!("[VFX] Failed to read settings: {}", e))?;
        serde_json::from_str(&content).map_err(|e| format!("[VFX] Failed to parse settings: {}", e))
    } else {
        Ok(VfxSettings::default())
    }
}

#[tauri::command(async)]
pub fn vfx_save_settings(_app: AppHandle, settings: VfxSettings) -> Result<(), String> {
    let app_dir = vfx_app_dir();
    std::fs::create_dir_all(&app_dir)
        .map_err(|e| format!("[VFX] Failed to create app data dir: {}", e))?;

    let settings_path = app_dir.join("vfx_settings.json");
    let content = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("[VFX] Failed to serialize settings: {}", e))?;

    std::fs::write(&settings_path, content)
        .map_err(|e| format!("[VFX] Failed to write settings: {}", e))?;

    vfx_info(&format!("Settings saved to {:?}", settings_path));
    Ok(())
}

// ============================================================================
// USMAP Auto-Update from rivals-depot
// ============================================================================

pub(crate) const USMAP_REPO_API: &str = // repakxtra: pub(crate), the Niagara step lists older USMAPs here too
    "https://api.github.com/repos/SpaceDepot/rivals-depot/contents/usmap?ref=main";
const USMAP_COMMITS_API_BASE: &str = "https://api.github.com/repos/SpaceDepot/rivals-depot/commits";

#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct VfxUsmapUpdateResult {
    /// True when a new file was downloaded
    pub updated: bool,
    /// True when the local copy already matches the latest available
    pub up_to_date: bool,
    /// True when no remote check was performed (custom user file in use)
    pub skipped: bool,
    /// Absolute path of the auto-managed local USMAP (if any)
    pub local_path: Option<String>,
    /// Filename of the latest USMAP
    pub filename: Option<String>,
    /// Friendly version label (e.g. "S7.5 / CL3484986")
    pub version: Option<String>,
    /// Build/changelist number parsed from filename
    pub build_number: Option<u64>,
    /// Latest commit date for this usmap file (YYYY-MM-DD)
    pub commit_date: Option<String>,
    /// Human readable status for the UI/log
    pub message: String,
}

fn read_vfx_settings_internal() -> VfxSettings {
    let p = vfx_app_dir().join("vfx_settings.json");
    if !p.exists() {
        return VfxSettings::default();
    }
    match std::fs::read_to_string(&p) {
        Ok(c) => serde_json::from_str(&c).unwrap_or_default(),
        Err(_) => VfxSettings::default(),
    }
}

fn write_vfx_settings_internal(settings: &VfxSettings) -> Result<(), String> {
    let dir = vfx_app_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("[VFX] Failed to create app data dir: {}", e))?;
    let p = dir.join("vfx_settings.json");
    let content = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("[VFX] Failed to serialize settings: {}", e))?;
    std::fs::write(&p, content).map_err(|e| format!("[VFX] Failed to write settings: {}", e))?;
    Ok(())
}

/// Extract the build/changelist number from a depot usmap filename like
/// `5.3.2-3484986+++depot_marvel+S7.5_release-Marvel.usmap`. Returns None if
/// the pattern does not match.
pub(crate) fn extract_usmap_build_number(name: &str) -> Option<u64> { // repakxtra: pub(crate) for xtra_niagara
    let after_dash = name.split_once('-')?.1;
    let cl_part = after_dash.split_once('+')?.0;
    cl_part.parse::<u64>().ok()
}

/// Pull a friendly version tag like `S7.5_release` out of the filename, if
/// present. Falls back to None.
fn extract_usmap_version_label(name: &str) -> Option<String> {
    // Pattern: `<engine>-<cl>+++depot_marvel+<RELEASE>-Marvel[+PY[_N]].usmap`
    let after_plusses = name.split("+++").nth(1)?;
    let after_marvel = after_plusses.split_once('+')?.1;
    let release = after_marvel.split('-').next()?;
    if release.is_empty() {
        None
    } else {
        Some(release.to_string())
    }
}

async fn fetch_usmap_commit_date(client: &reqwest::Client, file_name: &str) -> Option<String> {
    let path = format!("usmap/{}", file_name);
    let mut url = reqwest::Url::parse(USMAP_COMMITS_API_BASE).ok()?;
    url.query_pairs_mut()
        .append_pair("path", &path)
        .append_pair("per_page", "1");

    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;

    let json: serde_json::Value = resp.json().await.ok()?;
    let date = json
        .as_array()?
        .first()?
        .get("commit")?
        .get("committer")?
        .get("date")?
        .as_str()?;

    Some(date.split('T').next().unwrap_or(date).to_string())
}

/// repakxtra: a plain .usmap file name only, no folder, drive or .., so a depot listing cannot write outside the usmap folder
fn usmap_file(name: &str) -> Result<PathBuf, String> {
    if !crate::xtra_updater::safe_file_name(name) || !name.to_ascii_lowercase().ends_with(".usmap") {
        return Err(format!("[VFX] Unexpected usmap name in the depot listing: {name}"));
    }
    Ok(usmap_dir().join(name))
}

fn usmap_dir() -> PathBuf {
    vfx_app_dir().join("usmap")
}

// repakxtra: for the Niagara step (xtra_niagara.rs), which reads a mod's files with an older build's USMAP
pub(crate) fn managed_usmap_dir() -> PathBuf {
    usmap_dir()
}
pub(crate) fn saved_usmap_path() -> Option<String> {
    read_vfx_settings_internal().usmap_path.filter(|p| !p.is_empty())
}

/// Whether the selected USMAP exists, so the UI can hold the pipeline until it does.
#[tauri::command(async)]
pub fn vfx_usmap_exists(path: String) -> bool {
    !path.trim().is_empty() && Path::new(&path).is_file()
}

fn is_in_managed_dir(path: &str) -> bool {
    let managed = usmap_dir();
    if Path::new(path).starts_with(&managed) {
        return true;
    }
    // The file dialog can hand back a path whose casing/separators differ from
    // the one we build (e.g. `C:\Users\...` vs `C:\USERS\...`). Fall back to a
    // normalized comparison so a managed file picked through Browse is not
    // mistaken for a custom selection.
    let normalize = |s: &str| s.replace('/', "\\").to_lowercase();
    normalize(path).starts_with(&normalize(&managed.to_string_lossy()))
}

/// Check rivals-depot on GitHub for a newer USMAP and apply it.
///
/// Behavior:
/// - Uses GitHub Contents API with conditional `If-None-Match` (ETag) so a
///   cheap 304 response is the typical case after the first call.
/// - Picks the depot file with the highest changelist number as "latest".
/// - Downloads into `%APPDATA%/repakxtra/usmap/<filename>` and updates
///   `VfxSettings` (path/sha/etag/filename) on success.
/// - On an automatic check (`force = false`) a custom file the user picked
///   outside the managed directory is left alone — availability is only
///   reported. On a manual Fetch (`force = true`) the freshly downloaded
///   managed file always becomes the active selection and is persisted.
#[tauri::command]
pub async fn vfx_check_usmap_update(force: bool) -> Result<VfxUsmapUpdateResult, String> {
    // Read the selection after any earlier download has finished saving it.
    static CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _check = CHECK.lock().await;
    let mut settings = read_vfx_settings_internal();

    // repakxtra: automatic checks ask GitHub at most hourly, or every 5 minutes while the saved USMAP is older than the game
    static LAST_ASKED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if !force && settings.usmap_path.as_deref().is_some_and(|p| Path::new(p).exists()) {
        let game = crate::xtra_vfx::LAST_GAME_CL.load(std::sync::atomic::Ordering::Relaxed);
        let behind = settings.usmap_filename.as_deref().and_then(extract_usmap_build_number).is_some_and(|u| u < game);
        let window = std::time::Duration::from_secs(if behind { 5 * 60 } else { 60 * 60 });
        if LAST_ASKED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < window) {
            return Ok(VfxUsmapUpdateResult {
                up_to_date: true,
                local_path: settings.usmap_path.clone(),
                filename: settings.usmap_filename.clone(),
                version: settings.usmap_filename.as_deref().and_then(extract_usmap_version_label),
                build_number: settings.usmap_filename.as_deref().and_then(extract_usmap_build_number),
                commit_date: settings.usmap_commit_date.clone(),
                message: "USMAP checked recently".to_string(),
                ..Default::default()
            });
        }
    }
    *LAST_ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());

    // Build HTTP client with a short timeout so the UI is never blocked.
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("RepakX-VFX-Updater")
        .build()
        .map_err(|e| format!("[VFX] HTTP client error: {}", e))?;

    let mut req = client
        .get(USMAP_REPO_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if !force {
        if let Some(etag) = settings.usmap_etag.as_ref() {
            req = req.header("If-None-Match", etag.clone());
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            vfx_warn(&format!("USMAP check failed: {}", e));
            return Ok(VfxUsmapUpdateResult {
                message: format!("USMAP check failed: {}", e),
                local_path: settings.usmap_path.clone(),
                filename: settings.usmap_filename.clone(),
                ..Default::default()
            });
        }
    };

    let status = resp.status();

    // 304 Not Modified -> we already have the latest (or at least the same
    // remote listing as last time). Only treat as "up to date" if the local
    // file actually exists on disk.
    if status.as_u16() == 304 {
        let local_ok = settings
            .usmap_path
            .as_deref()
            .map(|p| Path::new(p).exists())
            .unwrap_or(false);
        if local_ok {
            let build_number = settings
                .usmap_filename
                .as_deref()
                .and_then(extract_usmap_build_number);
            // repakxtra: the date saved with the file, fetched (and saved) only when missing
            let commit_date = match (settings.usmap_commit_date.clone(), settings.usmap_filename.clone()) {
                (Some(date), _) => Some(date),
                (None, Some(file_name)) => {
                    settings.usmap_commit_date = fetch_usmap_commit_date(&client, &file_name).await;
                    let _ = write_vfx_settings_internal(&settings);
                    settings.usmap_commit_date.clone()
                }
                _ => None,
            };

            vfx_info("USMAP already up to date (304 Not Modified)");
            return Ok(VfxUsmapUpdateResult {
                up_to_date: true,
                local_path: settings.usmap_path.clone(),
                filename: settings.usmap_filename.clone(),
                version: settings
                    .usmap_filename
                    .as_deref()
                    .and_then(extract_usmap_version_label),
                build_number,
                commit_date,
                message: "USMAP is up to date".to_string(),
                ..Default::default()
            });
        }
        // Local file missing — fall through and force a fresh listing.
        let resp2 = client
            .get(USMAP_REPO_API)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| format!("[VFX] Refetch failed after 304: {}", e))?;
        return apply_listing(client.clone(), resp2, &mut settings, force).await;
    }

    if !status.is_success() {
        let msg = format!("GitHub returned status {}", status);
        vfx_warn(&format!("USMAP check: {}", msg));
        return Ok(VfxUsmapUpdateResult {
            message: msg,
            local_path: settings.usmap_path.clone(),
            filename: settings.usmap_filename.clone(),
            ..Default::default()
        });
    }

    apply_listing(client, resp, &mut settings, force).await
}

async fn apply_listing(
    client: reqwest::Client,
    resp: reqwest::Response,
    settings: &mut VfxSettings,
    force: bool,
) -> Result<VfxUsmapUpdateResult, String> {
    // Capture ETag before consuming the body.
    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("[VFX] Failed to parse listing: {}", e))?;
    let entries = json
        .as_array()
        .ok_or_else(|| "[VFX] Unexpected listing format".to_string())?;

    // Find the .usmap entry with the highest build/CL number.
    let latest = entries
        .iter()
        .filter(|e| e.get("type").and_then(|t| t.as_str()) == Some("file"))
        .filter_map(|e| {
            let name = e.get("name")?.as_str()?;
            if !name.ends_with(".usmap") {
                return None;
            }
            let cl = extract_usmap_build_number(name)?;
            Some((cl, e))
        })
        .max_by_key(|(cl, _)| *cl)
        .map(|(_, e)| e);

    let latest = match latest {
        Some(e) => e,
        None => {
            return Ok(VfxUsmapUpdateResult {
                message: "No usmap files found in rivals-depot".to_string(),
                local_path: settings.usmap_path.clone(),
                filename: settings.usmap_filename.clone(),
                ..Default::default()
            });
        }
    };

    let latest_name = latest
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let latest_sha = latest
        .get("sha")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let download_url = latest
        .get("download_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let version_label = extract_usmap_version_label(&latest_name);
    let build_number = extract_usmap_build_number(&latest_name);

    if latest_name.is_empty() || latest_sha.is_empty() || download_url.is_empty() {
        return Ok(VfxUsmapUpdateResult {
            message: "Latest usmap entry is missing fields".to_string(),
            ..Default::default()
        });
    }

    // repakxtra: reuse the saved date while the latest file is the one it belongs to
    let commit_date = match &settings.usmap_commit_date {
        Some(date) if settings.usmap_filename.as_deref() == Some(latest_name.as_str()) => Some(date.clone()),
        _ => fetch_usmap_commit_date(&client, &latest_name).await,
    };
    settings.usmap_commit_date = commit_date.clone();

    // Determine whether the user is currently using a managed path or a
    // custom one. Don't overwrite a custom file silently.
    let user_has_custom = match settings.usmap_path.as_deref() {
        Some(p) => !p.is_empty() && !is_in_managed_dir(p),
        None => false,
    };
    // A manual Fetch is an explicit request for the latest depot file, so it
    // always takes over the selection — including over a custom one.
    let adopt_managed = force || !user_has_custom;

    let managed_target = usmap_file(&latest_name)?;
    let local_managed_ok =
        managed_target.exists() && settings.usmap_sha.as_deref() == Some(latest_sha.as_str());

    // Always persist the new etag (cheap), even when nothing else changes.
    if let Some(et) = etag.as_ref() {
        settings.usmap_etag = Some(et.clone());
    }

    if local_managed_ok {
        // The managed copy already matches the depot, so the tracked filename
        // is correct regardless of which file is currently selected.
        settings.usmap_filename = Some(latest_name.clone());
        if adopt_managed {
            settings.usmap_path = Some(managed_target.to_string_lossy().to_string());
        }
        write_vfx_settings_internal(settings)?;
        vfx_info(&format!("USMAP up to date: {}", latest_name));
        return Ok(VfxUsmapUpdateResult {
            up_to_date: true,
            skipped: !adopt_managed,
            local_path: if adopt_managed {
                Some(managed_target.to_string_lossy().to_string())
            } else {
                settings.usmap_path.clone()
            },
            filename: Some(latest_name),
            version: version_label,
            build_number,
            commit_date,
            message: "USMAP is up to date".to_string(),
            ..Default::default()
        });
    }

    // Need to download. Stream raw bytes to disk.
    std::fs::create_dir_all(usmap_dir())
        .map_err(|e| format!("[VFX] Failed to create usmap dir: {}", e))?;

    vfx_info(&format!("Downloading latest USMAP: {}", latest_name));
    let bytes = client
        .get(&download_url)
        .send()
        .await
        .map_err(|e| format!("[VFX] Download failed: {}", e))?
        .error_for_status()
        .map_err(|e| format!("[VFX] Download HTTP error: {}", e))?
        .bytes()
        .await
        .map_err(|e| format!("[VFX] Download body error: {}", e))?;

    crate::hero_assets::write_whole(&managed_target, &bytes) // repakxtra: never half a usmap under its name
        .map_err(|e| format!("[VFX] Failed to write usmap: {}", e))?;

    // Clean up the previous managed file if it has a different name.
    if let Some(old_name) = settings.usmap_filename.clone() {
        if old_name != latest_name {
            if let Some(old_path) = usmap_file(&old_name).ok().filter(|p| p.exists()) {
                let _ = std::fs::remove_file(&old_path);
            }
        }
    }

    settings.usmap_sha = Some(latest_sha);
    settings.usmap_filename = Some(latest_name.clone());
    if adopt_managed {
        settings.usmap_path = Some(managed_target.to_string_lossy().to_string());
    }
    write_vfx_settings_internal(settings)?;

    vfx_info(&format!(
        "USMAP updated to {} ({} bytes)",
        latest_name,
        bytes.len()
    ));

    Ok(VfxUsmapUpdateResult {
        updated: true,
        skipped: !adopt_managed,
        local_path: if adopt_managed {
            Some(managed_target.to_string_lossy().to_string())
        } else {
            settings.usmap_path.clone()
        },
        filename: Some(latest_name.clone()),
        version: version_label,
        build_number,
        commit_date,
        message: if !adopt_managed {
            format!(
                "Latest USMAP downloaded ({}). Custom selection kept; click Fetch to switch.",
                latest_name
            )
        } else if user_has_custom {
            format!(
                "USMAP updated to {} (replaced custom selection)",
                latest_name
            )
        } else {
            format!("USMAP updated to {}", latest_name)
        },
        ..Default::default()
    })
}

// ============================================================================
// Older USMAPs for pre-update mods
// ============================================================================

// shortcut: only this many builds back are tried, raise it if a mod needs an older layout
const MAX_OLDER_USMAPS: usize = 8;

#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct VfxRawMaterialRecovery {
    /// Materials that parsed with an older usmap
    pub recovered: usize,
    /// Materials still unparsed, relative to the JSON dir
    pub remaining: Vec<String>,
}

/// Depot usmaps below `current_build`, newest first, as (filename, download url).
fn older_usmaps(listing: &serde_json::Value, current_build: u64) -> Vec<(String, String)> {
    let mut usmaps: Vec<(u64, String, String)> = listing
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?;
            let url = entry.get("download_url")?.as_str()?;
            let build = extract_usmap_build_number(name)?;
            (name.ends_with(".usmap") && build < current_build)
                .then(|| (build, name.to_string(), url.to_string()))
        })
        .collect();

    usmaps.sort_by(|a, b| b.0.cmp(&a.0));
    usmaps.dedup_by_key(|usmap| usmap.0);
    usmaps
        .into_iter()
        .take(MAX_OLDER_USMAPS)
        .map(|(_, name, url)| (name, url))
        .collect()
}

/// Local path of a depot usmap, downloaded on first use so mods of the same era reuse it.
async fn fetch_older_usmap(
    client: &reqwest::Client,
    name: &str,
    url: &str,
) -> Result<PathBuf, String> {
    let path = usmap_file(name)?;
    if path.exists() {
        return Ok(path);
    }

    vfx_info(&format!("Downloading older USMAP: {}", name));
    let bytes = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("[VFX] Download failed: {}", e))?
        .error_for_status()
        .map_err(|e| format!("[VFX] Download HTTP error: {}", e))?
        .bytes()
        .await
        .map_err(|e| format!("[VFX] Download body error: {}", e))?;

    std::fs::create_dir_all(usmap_dir())
        .map_err(|e| format!("[VFX] Failed to create usmap dir: {}", e))?;
    crate::hero_assets::write_whole(&path, &bytes).map_err(|e| format!("[VFX] Failed to write usmap: {}", e))?;
    Ok(path)
}

/// Re-read `raw` with older depot usmaps until none are left, keeping what is still raw in it.
async fn recover_with_older_usmaps(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_dir: &str,
    raw: &mut Vec<String>,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("RepakX-VFX-Updater")
        .build()
        .map_err(|e| format!("[VFX] HTTP client error: {}", e))?;

    let listing: serde_json::Value = client
        .get(USMAP_REPO_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("[VFX] Listing failed: {}", e))?
        .error_for_status()
        .map_err(|e| format!("[VFX] Listing HTTP error: {}", e))?
        .json()
        .await
        .map_err(|e| format!("[VFX] Failed to parse listing: {}", e))?;

    // A custom usmap has no build in its name, so every depot build is a candidate.
    let current_build = Path::new(usmap_path)
        .file_name()
        .and_then(|name| extract_usmap_build_number(&name.to_string_lossy()))
        .unwrap_or(u64::MAX);

    for (name, url) in older_usmaps(&listing, current_build) {
        let older = fetch_older_usmap(&client, &name, &url).await?;
        reconvert_uassets_to_json(
            tool_path,
            &older.to_string_lossy(),
            input_dir,
            output_dir,
            raw,
        )
        .await?;

        *raw = find_raw_assets(output_dir, raw);
        vfx_info(&format!("{} leaves {} materials raw", name, raw.len()));
        if raw.is_empty() {
            break;
        }
    }

    Ok(())
}

/// A layout change in an update leaves materials cooked before it unparseable under the new
/// usmap, so they come out as raw exports with no parameters. Only their scalar and vector
/// parameters are used here, and those sit ahead of the overrides such updates have shifted,
/// so settling for the newest usmap that parses cannot change the values read.
#[tauri::command]
pub async fn vfx_recover_raw_materials(
    app: AppHandle,
    usmap_path: String,
    input_dir: String,
    output_dir: String,
    material_assets: Vec<String>,
) -> Result<VfxRawMaterialRecovery, String> {
    crate::xtra_lock::output(std::path::Path::new(&output_dir)).map_err(crate::xtra_lock::plain)?; // repakxtra
    let mut raw = find_raw_assets(&output_dir, &material_assets);
    if raw.is_empty() {
        return Ok(VfxRawMaterialRecovery::default());
    }

    let total = raw.len();
    vfx_warn(&format!(
        "{} materials did not parse with {}",
        total, usmap_path
    ));

    // Being offline is not fatal: the assets that did parse can still update.
    let tool_path = get_uasset_tool_path(&app)?;
    if let Err(e) =
        recover_with_older_usmaps(&tool_path, &usmap_path, &input_dir, &output_dir, &mut raw).await
    {
        vfx_warn(&format!("Older USMAP fallback stopped: {}", e));
    }

    Ok(VfxRawMaterialRecovery {
        recovered: total - raw.len(),
        remaining: raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_depot_listing_never_names_a_file_outside_the_usmap_folder() {
        assert_eq!(usmap_file("5.3.2-3484986+++depot_marvel+S7.5_release-Marvel.usmap").unwrap(),
            usmap_dir().join("5.3.2-3484986+++depot_marvel+S7.5_release-Marvel.usmap"));
        for bad in ["..\\..\\x.usmap", "../x.usmap", "a/b.usmap", "C:\\x.usmap", "C:x.usmap", "\\\\server\\x.usmap", "x.usmap.", "x.exe", ""] {
            assert!(usmap_file(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn older_usmaps_are_newest_first_and_below_current() {
        let listing = serde_json::json!([
            {"name": "5.3.2-100+++depot_marvel+S1_release-Marvel.usmap", "download_url": "a"},
            {"name": "5.3.2-300+++depot_marvel+S3_release-Marvel.usmap", "download_url": "c"},
            {"name": "5.3.2-200+++depot_marvel+S2_release-Marvel.usmap", "download_url": "b"},
            {"name": "5.3.2-200+++depot_marvel+S2_release-Marvel+PY.usmap", "download_url": "b2"},
            {"name": "5.3.2-400+++depot_marvel+S4_release-Marvel.usmap", "download_url": "d"},
            {"name": "5.3.2-150+++depot_marvel+S1_release-Marvel.txt", "download_url": "e"},
        ]);

        let urls: Vec<String> = older_usmaps(&listing, 400)
            .into_iter()
            .map(|(_, url)| url)
            .collect();

        assert_eq!(urls, ["c", "b", "a"]);
    }
}
