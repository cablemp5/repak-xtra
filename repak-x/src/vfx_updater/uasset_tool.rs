//! VFX Updater - Isolated UAssetTool Interactive Session
//!
//! This module manages a completely separate UAssetTool process from Repak-X's
//! existing uasset_toolkit. It provides async functions for VFX pipeline operations.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use super::logging::{vfx_debug, vfx_error, vfx_info, vfx_warn};
use super::models::VfxPipelineProgress;
use super::progress::VfxProgressSink;

#[derive(Serialize, Debug, Default, Clone)]
pub struct VfxUatRequest<'a> {
    pub action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usmap_path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    /// Base path for preserving relative directory structure in batch output
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_path: Option<String>,

    // --- Container-op fields (extract_iostore_legacy / create_mod_iostore). The C#
    //     tool reads each from these exact JSON keys via its `ProcessRequest` dispatch. ---
    /// Game `Paks` directory, for `extract_iostore_legacy`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_paks: Option<String>,
    /// Mod `.utoc`/directory to overlay, for `extract_iostore_legacy`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_path: Option<String>,
    /// Asset path filters, for `extract_iostore_legacy`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_patterns: Option<Vec<String>>,
    /// Input asset directory, for `create_mod_iostore`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_dir: Option<String>,
    /// Enable Oodle compression, for `create_mod_iostore` (default-on in the legacy CLI).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress: Option<bool>,
    /// Extract dependencies recursively, for `extract_iostore_legacy`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_deps: Option<bool>,
    /// repakxtra: convert on 75% of the cores instead of 50%, for `create_mod_iostore`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel: Option<bool>,
    /// repakxtra: raw files (audio banks, configs) in the input go into the companion .pak, for `create_mod_iostore`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hybrid: Option<bool>,
    /// repakxtra: leave out the bulk data (pixels, audio), for `extract_iostore_legacy`. Only the command line takes it
    /// (xtra_uat_cli.rs): the library extracts everything, and a request is not sent to it with this field.
    #[serde(skip)]
    pub no_bulk: bool,
    /// repakxtra: the mod may name classes the game no longer has, so a file that names one is no sign of a command line that
    /// lost the game's class names (xtra_uat_cli.rs): the caller looks at what it needs itself
    #[serde(skip)]
    pub unnamed: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct VfxUatResponse {
    pub success: bool,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

// The VFX pipeline used to drive an isolated child `UAssetTool.exe` over a stdin/stdout
// JSON line protocol. The tool now ships as an in-process NativeAOT library, so requests
// go through the shared `uasset_toolkit` FFI (`invoke_json`). The JSON request/response
// envelope is unchanged — only the transport differs (no child process, no exe on disk).

/// Ensure the in-process UAssetTool library is loaded. Cheap and idempotent: the global
/// toolkit is initialized once and kept for the process lifetime. The `_tool_path`
/// argument is retained for call-site compatibility but is unused — the native library
/// resolves itself next to the executable.
pub async fn ensure_vfx_uat_session(_tool_path: &Path) -> Result<(), String> {
    tokio::task::spawn_blocking(uasset_toolkit::init_global_toolkit)
        .await
        .map_err(|e| format!("[VFX] UAT init task failed: {}", e))?
        .map_err(|e| format!("[VFX] Failed to load UAssetTool library: {}", e))?;
    vfx_debug("UAT in-process library ready");
    Ok(())
}

/// No-op retained for API symmetry with the old child-process session. There is no
/// process to tear down — the in-process library lives for the process lifetime.
pub async fn close_vfx_uat_session() {
    vfx_debug("UAT session close requested (in-process library; nothing to tear down)");
}

/// Send one JSON request through the in-process UAssetTool FFI and parse the response.
/// The native call is synchronous, so it runs on a blocking thread to avoid stalling the
/// async runtime. The `_tool_path` argument is retained for call-site compatibility.
pub async fn run_vfx_uat_request(
    _tool_path: &Path,
    request: &VfxUatRequest<'_>,
) -> Result<VfxUatResponse, String> {
    crate::xtra_switches::tool_may()?;
    // repakxtra: extracts through the tool's parallel command line when it ships beside the app (xtra_uat_cli.rs). One
    // that fails (another copy starting at the same moment, a locked file) goes to the library below, as before
    match crate::xtra_uat_cli::extract(request).await {
        Some(Ok(r)) if r.success => return Ok(r),
        Some(Ok(r)) => vfx_warn(&format!("Command-line extract failed, using the library: {}", r.message)),
        Some(Err(e)) => vfx_warn(&format!("Command-line extract failed, using the library: {e}")),
        None => {}
    }
    let request_json = serde_json::to_string(request)
        .map_err(|e| format!("[VFX] Failed to serialize request: {}", e))?;
    // repakxtra: the action and size, not the whole request or response: they list every file, and each line is flushed
    vfx_debug(&format!("UAT request: {} ({} bytes)", request.action, request_json.len()));

    let response_json =
        if uasset_toolkit::trace::enabled() { // stamp:skip
            tokio::task::spawn_blocking(uasset_toolkit::trace::blocking(move || uasset_toolkit::invoke_json(&request_json))) // stamp:skip
        } else { // stamp:skip
        tokio::task::spawn_blocking(move || uasset_toolkit::invoke_json(&request_json))
        } // stamp:skip
            .await
            .map_err(|e| format!("[VFX] UAT request task failed: {}", e))?
            .map_err(|e| format!("[VFX] UAT invoke failed: {}", e))?;

    let response: VfxUatResponse = serde_json::from_str(&response_json).map_err(|e| {
        format!(
            "[VFX] Failed to parse UAT response: {} (response: {})",
            e, response_json
        )
    })?;

    let message = if request.action == "to_json" && request.output_path.is_none() && response.success { "Decoded in memory" } else { &response.message };
    vfx_debug(&format!("UAT response: success={}, message={} ({} bytes)", response.success, message, response_json.len()));
    Ok(response)
}

fn find_uassets_recursive(
    dir: &Path,
    base_dir: &Path,
    files: &mut Vec<String>,
) -> Result<(), String> {
    if dir.is_dir() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                find_uassets_recursive(&path, base_dir, files)?;
            } else if path.extension().map_or(false, |ext| ext == "uasset") {
                // Return full absolute path, not relative
                let path_str = path.to_string_lossy().replace("\\", "/");
                files.push(path_str);
            }
        }
    }
    Ok(())
}

fn find_uasset_paths(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    if dir.is_dir() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                find_uasset_paths(&path, files)?;
            } else if path.extension().map_or(false, |ext| ext == "uasset") {
                files.push(path);
            }
        }
    }
    Ok(())
}

fn find_json_paths(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    if dir.is_dir() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                find_json_paths(&path, files)?;
            } else if path.extension().map_or(false, |ext| ext == "json") {
                files.push(path);
            }
        }
    }
    Ok(())
}

fn find_json_strings(dir: &Path, files: &mut Vec<String>) -> Result<(), String> {
    if dir.is_dir() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                find_json_strings(&path, files)?;
            } else if path.extension().map_or(false, |ext| ext == "json") {
                files.push(path.to_string_lossy().to_string());
            }
        }
    }
    Ok(())
}

/// The extract of a mod whose files name classes the game dropped, without the second run that looks for a lost name: the files left with an unnamed class are counted from the packages first. None for any other mod.
async fn extract_once(request: &VfxUatRequest<'_>, only: Option<Vec<String>>) -> Option<VfxUatResponse> {
    if !crate::xtra_native_route::enabled() || !crate::xtra_switches::fallback() {
        return None;
    }
    let (paks, source, out) = (request.game_paks.clone()?, request.mod_path.clone()?, request.output_path.clone()?);
    let dropped = crate::blocking(move || Ok(crate::xtra_native_route::dropped(Path::new(&paks), Path::new(&source), only.as_deref()))).await.ok()?.filter(|&n| n > 0)?;
    let done = crate::xtra_uat_cli::extract(&VfxUatRequest { unnamed: true, ..request.clone() }).await?.ok().filter(|r| r.success)?;
    let written: Vec<_> = done.data.as_ref()?.get("files")?.as_array()?.iter().filter_map(|f| f.as_str()).map(|f| Path::new(&out).join(f)).collect();
    (crate::xtra_uat_cli::unnamed(&written) <= dropped).then_some(done)
}

#[cfg(all(test, windows))]
mod once {
    use super::*;

    /// A mod naming dropped classes gives the same files in one served extract as in the two it took.
    #[test]
    #[ignore = "reads the library (RX_MODS) and the game (RX_PAKS), and needs UAssetTool's command line beside the test"]
    fn one_extract_gives_the_files_two_did() {
        std::env::set_var("REPAKXTRA_NATIVE_FIRST", "1");
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let (mods, paks) = (var("RX_MODS"), var("RX_PAKS"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let files = |root: &Path| walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file())
            .map(|e| (e.path().strip_prefix(root).unwrap().to_owned(), std::fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
        let (mut mods_seen, mut left) = (0, 0);
        for m in std::fs::read_dir(mods).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")) {
            if mods_seen == 8 { break }
            let Some(n) = crate::xtra_native_route::dropped(&paks, &m, None).filter(|&n| n > 0) else { continue };
            let dir = tempfile::tempdir().unwrap();
            let request = |to: &str| VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(paks.to_string_lossy().to_string()), mod_path: Some(m.to_string_lossy().to_string()), output_path: Some(dir.path().join(to).to_string_lossy().to_string()), with_deps: Some(false), ..Default::default() };
            let t = std::time::Instant::now();
            let once = rt.block_on(extract_once(&request("once"), None));
            let first = t.elapsed();
            assert!(rt.block_on(crate::xtra_uat_cli::extract(&request("twice"))).unwrap().unwrap().success);
            println!("{}: {n} name a dropped class, taken {}, {first:.1?} against {:.1?}", m.display(), once.is_some(), t.elapsed() - first);
            let (a, b) = (files(&dir.path().join("once")), files(&dir.path().join("twice")));
            assert!(once.is_none() || a == b, "{}", m.display());
            mods_seen += usize::from(once.is_some());
            left += usize::from(once.is_none());
        }
        println!("{mods_seen} mods the same, {left} left to two");
        assert!(mods_seen >= 3);
    }
}

/// `only`: just these paths of the mod, as this extract writes them. The tool answers a path it cannot find with every package holding it, the game's too, so the rest of its answer is dropped.
pub async fn extract_mod_assets(
    tool_path: &Path,
    game_paks: &str,
    mod_path: &str,
    output_dir: &str,
    only: Option<Vec<String>>,
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, String> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    progress.emit(VfxPipelineProgress {
        stage: "Extract Mod Assets".to_string(),
        step: 1,
        current: 0,
        total: 1,
        message: "Extracting mod assets from IOStore...".to_string(),
    });

    vfx_debug(&format!(
        "extract_mod_assets\n  game_paks: {}\n  mod_path: {}\n  output_dir: {}",
        game_paks, mod_path, output_dir
    ));

    // No deps: this pass defines what "the mod" is, and imports resolve in memory anyway.
    let request = VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(game_paks.to_string()),
        mod_path: Some(mod_path.to_string()),
        output_path: Some(output_dir.to_string()),
        with_deps: Some(false),
        filter_patterns: only.as_ref().map(|o| o.iter().map(|p| crate::xtra_niagara::filter_of(p.strip_suffix(".uasset").unwrap_or(p))).collect()),
        ..Default::default()
    };
    let once = extract_once(&request, only.clone()).await;
    let only: Option<std::collections::HashSet<String>> = only.map(|o| o.iter().map(|p| p.to_ascii_lowercase()).collect());

    let response = match once {
        Some(done) => done,
        None => run_vfx_uat_request(tool_path, &request).await?,
    };
    if !response.success {
        return Err(format!(
            "[VFX] Extract mod assets failed: {}",
            response.message
        ));
    }

    let mut assets = Vec::new();
    let mut list_lines = Vec::new();

    if let Some(data) = response.data {
        if let Some(files) = data.get("files").and_then(|f| f.as_array()) {
            for file in files {
                if let Some(s) = file.as_str() {
                    if s.ends_with(".uasset") && only.as_ref().is_none_or(|o| o.contains(&s.replace('\\', "/").to_ascii_lowercase())) {
                        // For uasset_list.txt (relative, no extension)
                        let list_entry = s[..s.len() - 7].to_string();
                        list_lines.push(list_entry);

                        // For the return value (absolute, with extension)
                        let abs_path = Path::new(output_dir).join(s).to_string_lossy().replace("\\", "/");
                        assets.push(abs_path);
                    }
                }
            }
        }
    }

    // An empty result means the tool could not read the mod; continuing would only
    // produce an empty output mod further down the pipeline.
    if assets.is_empty() {
        vfx_error(&format!("No assets extracted from mod: {}", response.message));
        return Err(format!(
            "[VFX] No assets could be extracted from the mod ({})",
            response.message
        ));
    }

    // Sort to ensure deterministic order
    assets.sort();
    list_lines.sort();

    let list_path = Path::new(output_dir).join("uasset_list.txt");
    let list_content = list_lines.join("\n");
    let _ = fs::write(&list_path, &list_content);
    vfx_debug(&format!(
        "Wrote uasset_list.txt with {} entries",
        assets.len()
    ));

    progress.emit(VfxPipelineProgress {
        stage: "Extract Mod Assets".to_string(),
        step: 1,
        current: 1,
        total: 1,
        message: format!("Extracted {} assets", assets.len()),
    });

    Ok(assets)
}

pub async fn convert_uassets_to_json(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_dir: &str,
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, String> {
    convert_json_batch(tool_path, usmap_path, input_dir, output_dir, progress).await.map_err(|e| e.why)
}

pub(crate) struct JsonBatchError {
    pub(crate) why: String,
    errors: Option<Vec<String>>,
}

impl From<String> for JsonBatchError {
    fn from(why: String) -> Self { Self { why, errors: None } }
}

pub(crate) enum JsonRead {
    Decoded(serde_json::Value),
    Rejected,
    Unavailable,
}

pub(crate) async fn reread_json(usmap: &str, input: &Path, output: &Path, error: Option<&JsonBatchError>, unique_name: bool) -> JsonRead {
    let readable = |p: &Path| std::fs::File::open(p).is_ok();
    let sidecar = input.with_extension("uexp");
    if !readable(input) || !readable(Path::new(usmap)) || !sidecar.try_exists().is_ok_and(|exists| !exists || readable(&sidecar)) {
        return JsonRead::Unavailable;
    }
    let request = VfxUatRequest { action: "to_json", file_path: Some(input.to_string_lossy().into_owned()), usmap_path: Some(usmap), ..Default::default() };
    let name = input.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    reread_json_with(output, error, name, unique_name, async || run_vfx_uat_request(Path::new(""), &request).await).await
}

async fn reread_json_with(output: &Path, error: Option<&JsonBatchError>, name: &str, unique_name: bool, read: impl AsyncFn() -> Result<VfxUatResponse, String>) -> JsonRead {
    use std::io::Write;
    let probe = || {
        let dir = output.parent().ok_or_else(|| std::io::Error::other("No JSON output folder"))?;
        std::fs::create_dir_all(dir)?;
        tempfile::NamedTempFile::new_in(dir)?.write_all(b"{}")
    };
    if error.is_some_and(|e| e.errors.is_none()) || probe().is_err() { return JsonRead::Unavailable; }

    // Decoding alone without an output path separates a real decode error from the batch writer's errors.
    let decoded = |response: &VfxUatResponse| serde_json::from_str::<serde_json::Value>(&response.message).ok()
        .filter(|j| j["Exports"].is_array()).map_or(JsonRead::Unavailable, JsonRead::Decoded);
    let Ok(first) = read().await else { return JsonRead::Unavailable };
    if first.success { return decoded(&first); }
    let Some(reason) = first.message.strip_prefix("Failed to convert to JSON: ") else { return JsonRead::Unavailable };
    let same_error = |message: &str| message.strip_prefix(name).and_then(|m| m.strip_prefix(": ")) == Some(reason);
    if unique_name && error.and_then(|e| e.errors.as_ref()).is_some_and(|errors| errors.iter().any(|m| same_error(m))) {
        return JsonRead::Rejected;
    }
    match read().await {
        Ok(second) if second.success => decoded(&second),
        Ok(second) if second.message == first.message => JsonRead::Rejected,
        _ => JsonRead::Unavailable,
    }
}

pub(crate) async fn convert_json_batch(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_dir: &str,
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, JsonBatchError> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    progress.emit(VfxPipelineProgress {
        stage: "Converting UAssets to JSON".to_string(),
        step: 2,
        current: 0,
        total: 1,
        message: "Converting assets...".to_string(),
    });

    let list_path = Path::new(input_dir).join("uasset_list.txt");
    let mut file_paths = Vec::new();
    if list_path.exists() {
        if let Ok(content) = fs::read_to_string(&list_path) {
            for line in content.lines() {
                let line = line.trim();
                if !line.is_empty() {
                    let mut path = Path::new(input_dir).join(line);
                    path.set_extension("uasset");
                    file_paths.push(path.to_string_lossy().to_string());
                }
            }
        }
    } else {
        vfx_warn("uasset_list.txt not found, falling back to scanning directory");
        let mut uasset_paths = Vec::new();
        find_uasset_paths(Path::new(input_dir), &mut uasset_paths)?;
        file_paths = uasset_paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
    }

    vfx_debug(&format!(
        "convert_uassets_to_json (single batch)\n  input_dir: {}\n  output_dir: {}\n  usmap: {}\n  discovered_uasset_files: {}",
        input_dir, output_dir, usmap_path, file_paths.len()
    ));

    if file_paths.is_empty() {
        vfx_warn("No .uasset files found to convert");
        return Ok(Vec::new());
    }

    vfx_info(&format!(
        "Converting {} files in single batch using base_path preservation",
        file_paths.len()
    ));

    // Single request with all files - base_path preserves directory structure
    let request = VfxUatRequest {
        action: "batch_to_json",
        file_paths: Some(file_paths.clone()),
        usmap_path: Some(usmap_path),
        output_path: Some(output_dir.to_string()),
        base_path: Some(input_dir.to_string()), // Preserves relative structure
        ..Default::default()
    };

    let mut converted_files = Vec::new();

    match run_vfx_uat_request(tool_path, &request).await {
        Ok(response) => {
            if response.success {
                // Extract converted file list from response if available
                if let Some(data) = &response.data {
                    if let Some(files) = data.get("files").and_then(|f| f.as_array()) {
                        for f in files {
                            if let Some(s) = f.as_str() {
                                converted_files.push(s.to_string());
                            }
                        }
                    }
                }
                vfx_info(&format!(
                    "to_json summary: success={}, total={}",
                    file_paths.len(),
                    file_paths.len()
                ));
            } else {
                let sample = response
                    .data
                    .as_ref()
                    .and_then(|d| d.get("errors"))
                    .and_then(|e| e.as_array())
                    .map(|arr| {
                        for e in arr.iter().filter_map(|e| e.as_str()).take(10) {
                            vfx_error(&format!("to_json: {}", e));
                        }
                        arr.iter()
                            .filter_map(|e| e.as_str())
                            .take(3)
                            .collect::<Vec<_>>()
                            .join(" || ")
                    })
                    .unwrap_or_default();
                vfx_error(&format!("Batch to_json failed: {}", response.message));
                let why = if sample.is_empty() {
                    format!("Batch conversion failed: {}", response.message)
                } else {
                    format!("Batch conversion failed: {} (first errors: {})", response.message, sample)
                };
                let errors = response.data.as_ref().filter(|d| d.get("fail_count").and_then(serde_json::Value::as_u64).is_some())
                    .map(|d| d.get("errors").and_then(|e| e.as_array()).into_iter().flatten().filter_map(|e| e.as_str().map(str::to_owned)).collect());
                return Err(JsonBatchError { why, errors });
            }
        }
        Err(e) => {
            vfx_error(&format!("Batch to_json request failed: {}", e));
            return Err(format!("Batch conversion failed: {}", e).into());
        }
    }

    // Fallback: if the UAT response did not include a `files` list, enumerate
    // the produced JSON files from disk so downstream pipeline steps receive
    // the real conversion output instead of an empty list.
    if converted_files.is_empty() {
        let mut json_paths = Vec::new();
        find_json_paths(Path::new(output_dir), &mut json_paths)?;
        converted_files = json_paths
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        vfx_debug(&format!(
            "to_json response had no `files` field; enumerated {} JSON files from {}",
            converted_files.len(),
            output_dir
        ));
    }

    Ok(converted_files)
}

/// The assets whose JSON holds a raw export, i.e. the usmap used could not parse them.
/// `assets` and the result are relative to `json_dir`.
pub fn find_raw_assets(json_dir: &str, assets: &[String]) -> Vec<String> {
    assets
        .iter()
        .filter(|asset| {
            let json = Path::new(json_dir).join(asset.as_str()).with_extension("json");
            fs::read_to_string(json)
                .map_or(false, |text| text.contains("UAssetAPI.ExportTypes.RawExport,"))
        })
        .cloned()
        .collect()
}

/// Convert only `assets` (relative to `input_dir`), replacing their JSON in `output_dir`.
pub async fn reconvert_uassets_to_json(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_dir: &str,
    assets: &[String],
) -> Result<(), String> {
    let file_paths = assets
        .iter()
        .map(|asset| Path::new(input_dir).join(asset).to_string_lossy().to_string())
        .collect();

    let request = VfxUatRequest {
        action: "batch_to_json",
        file_paths: Some(file_paths),
        usmap_path: Some(usmap_path),
        output_path: Some(output_dir.to_string()),
        base_path: Some(input_dir.to_string()),
        ..Default::default()
    };

    let response = run_vfx_uat_request(tool_path, &request).await?;
    if response.success {
        Ok(())
    } else {
        Err(format!("Batch conversion failed: {}", response.message))
    }
}

pub async fn convert_json_to_uassets(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_dir: &str,
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, String> {
    let mut json_files = Vec::new();
    find_json_paths(Path::new(input_dir), &mut json_files)?;

    if json_files.is_empty() {
        return Ok(Vec::new());
    }

    progress.emit(VfxPipelineProgress {
        stage: "Converting JSON to UAssets".to_string(),
        step: 7,
        current: 0,
        total: 1,
        message: format!(
            "Converting {} JSON files in single batch...",
            json_files.len()
        ),
    });

    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    vfx_debug(&format!(
        "convert_json_to_uassets (single batch)\n  input_dir: {}\n  output_dir: {}\n  usmap: {}\n  discovered_json_files: {}",
        input_dir, output_dir, usmap_path, json_files.len()
    ));

    // Flatten all file paths to strings
    let file_paths: Vec<String> = json_files
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();

    vfx_info(&format!(
        "Converting {} JSON files in single batch using base_path preservation",
        file_paths.len()
    ));

    // Single request with all files - base_path preserves directory structure
    let request = VfxUatRequest {
        action: "batch_from_json",
        file_paths: Some(file_paths.clone()),
        usmap_path: Some(usmap_path),
        output_path: Some(output_dir.to_string()),
        base_path: Some(input_dir.to_string()), // Preserves relative structure
        ..Default::default()
    };

    match run_vfx_uat_request(tool_path, &request).await {
        Ok(response) => {
            if response.success {
                vfx_info(&format!(
                    "from_json summary: success={}, total={}",
                    file_paths.len(),
                    file_paths.len()
                ));
            } else {
                // The tool reports each file's failure in `data.errors`; log them all and
                // surface the first few so the real cause is visible (not just "0/N").
                let sample = response
                    .data
                    .as_ref()
                    .and_then(|d| d.get("errors"))
                    .and_then(|e| e.as_array())
                    .map(|arr| {
                        for e in arr.iter().filter_map(|e| e.as_str()) {
                            vfx_error(&format!("from_json: {}", e));
                        }
                        arr.iter()
                            .filter_map(|e| e.as_str())
                            .take(3)
                            .collect::<Vec<_>>()
                            .join(" || ")
                    })
                    .unwrap_or_default();
                vfx_error(&format!("Batch from_json failed: {}", response.message));
                return Err(format!(
                    "Batch conversion failed: {} — first errors: {}",
                    response.message, sample
                ));
            }
        }
        Err(e) => {
            vfx_error(&format!("Batch from_json request failed: {}", e));
            return Err(format!("Batch conversion failed: {}", e));
        }
    }

    let mut uasset_paths = Vec::new();
    find_uasset_paths(Path::new(output_dir), &mut uasset_paths)?;
    let uasset_files = uasset_paths
        .into_iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    progress.emit(VfxPipelineProgress {
        stage: "Converting JSON to UAssets".to_string(),
        step: 7,
        current: 1,
        total: 1,
        message: format!("Converted {} files", uasset_files.len()),
    });

    Ok(uasset_files)
}

pub async fn extract_vanilla_assets(
    tool_path: &Path,
    game_paks: &str,
    output_dir: &str,
    filter_patterns: &[String],
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, String> {
    extract_vanilla_assets_split(tool_path, game_paks, output_dir, filter_patterns, &[], progress).await
}

/// repakxtra: whether a legacy package (its .uasset, the header with the name map) names a class, struct or enum that
/// another package defines: a Blueprint's generated class or a user-defined struct or enum. Their schemas come from that
/// package on disk, so it is extracted with its dependencies. Conservative: a name that only appears in a string still
/// counts (the extract then takes its dependencies, as before). A file that is not there needs nothing.
pub(crate) fn uses_outside_schemas(uasset: &Path) -> bool {
    const MARKERS: [&[u8]; 3] = [b"BlueprintGeneratedClass", b"UserDefinedStruct", b"UserDefinedEnum"];
    fs::read(uasset).is_ok_and(|bytes| MARKERS.iter().any(|m| bytes.windows(m.len()).any(|w| w == *m)))
}

/// repakxtra: `no_deps`, the ones among `filter_patterns` extracted without their dependencies: a material instance's
/// JSON is the same without them (1,263 checked across four VFX mods, only the list of referenced files not on disk
/// differs), and the dependencies were most of the extract (3,386 files for 375 materials, 20.5 s against 5.7 s).
pub async fn extract_vanilla_assets_split(
    tool_path: &Path,
    game_paks: &str,
    output_dir: &str,
    filter_patterns: &[String],
    no_deps: &[String],
    progress: &dyn VfxProgressSink,
) -> Result<Vec<String>, String> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    if filter_patterns.is_empty() {
        return Err("[VFX] No filter patterns provided for vanilla extraction".to_string());
    }

    progress.emit(VfxPipelineProgress {
        stage: "Extract Vanilla Assets".to_string(),
        step: 4,
        current: 0,
        total: 1,
        message: format!("Extracting {} vanilla assets...", filter_patterns.len()),
    });

    let normalized_patterns: Vec<String> = filter_patterns
        .iter()
        .map(|pattern| {
            let mut p = pattern.replace("\\", "/");
            if p.ends_with(".uasset") {
                p = p[..p.len() - 7].to_string();
            } else if p.ends_with(".uexp") {
                p = p[..p.len() - 5].to_string();
            }
            p
        })
        .collect();

    // The caller's patterns are extract-dir paths; the extractor filters on package paths.
    let package_patterns: Vec<String> = normalized_patterns
        .iter()
        .map(|p| to_package_path(p))
        .collect();

    vfx_debug(&format!(
        "extract_vanilla_assets\n  game_paks: {}\n  output_dir: {}\n  filter_patterns ({}):",
        game_paks,
        output_dir,
        package_patterns.len()
    ));
    for (i, p) in package_patterns.iter().enumerate().take(20) {
        vfx_debug(&format!("    [{}] {}", i, p));
    }
    if package_patterns.len() > 20 {
        vfx_debug(&format!(
            "    ... and {} more",
            package_patterns.len() - 20
        ));
    }

    // Mirrors the legacy CLI `extract_iostore_legacy <game_paks> <output> --filter ...`,
    // passing the patterns inline (the JSON handler takes a `filter_patterns` list, so the
    // old temp-filter-file round-trip is no longer needed).
    // Deps on: to_json pulls property schemas off referenced assets on disk (UAsset
    // PullSchemasFromAnotherAsset), so imports missing from the tree degrade the JSON.
    let plain: std::collections::HashSet<String> = no_deps.iter().map(|p| to_package_path(p.replace('\\', "/").trim_end_matches(".uasset")).to_lowercase()).collect();
    let (bare, deep): (Vec<(&String, String)>, Vec<(&String, String)>) =
        normalized_patterns.iter().zip(package_patterns.iter().cloned()).partition(|(_, p)| plain.contains(&p.to_lowercase()));
    let extract = |patterns: Vec<String>, with_deps: bool| async move {
        if patterns.is_empty() {
            return Ok(());
        }
        let request = VfxUatRequest {
            action: "extract_iostore_legacy",
            game_paks: Some(game_paks.to_string()),
            output_path: Some(output_dir.to_string()),
            filter_patterns: Some(patterns),
            with_deps: Some(with_deps),
            ..Default::default()
        };
        let response = run_vfx_uat_request(tool_path, &request).await?;
        if !response.success {
            return Err(format!("[VFX] Vanilla extraction failed: {}", response.message));
        }
        Ok(())
    };
    extract(deep.into_iter().map(|(_, p)| p).collect(), true).await?;
    // repakxtra: one that turns out to use a class, struct or enum defined in another package (a Blueprint's) needs
    // that package on disk for its schema: extracted again, with its dependencies
    extract(bare.iter().map(|(_, p)| p.clone()).collect(), false).await?;
    let needs: Vec<String> = bare.into_iter().filter(|(rel, _)| uses_outside_schemas(&Path::new(output_dir).join(format!("{rel}.uasset")))).map(|(_, p)| p).collect();
    extract(needs, true).await?;

    let mut assets = Vec::new();
    find_uassets_recursive(Path::new(output_dir), Path::new(output_dir), &mut assets)?;

    if assets.is_empty() {
        vfx_warn(&format!(
            "Vanilla extraction matched none of the {} requested assets — the game has no counterpart for them, or the filter paths no longer match the tool's package paths",
            normalized_patterns.len()
        ));
        return Ok(assets);
    }

    // The deps stay on disk for schema resolution but are not themselves converted:
    // uasset_list.txt narrows the next step back down to the assets that were asked for.
    let (requested, mut list_lines) = filter_extracted_vanilla(Path::new(output_dir), &assets, &package_patterns);
    let dependencies = assets.len() - requested.len();

    let list_path = Path::new(output_dir).join("uasset_list.txt");
    if requested.is_empty() {
        let _ = fs::write(&list_path, "");
        vfx_info(&format!(
            "Vanilla extract: none of the {} requested assets matched by path ({} cached files in output dir)",
            normalized_patterns.len(),
            assets.len()
        ));
    } else {
        list_lines.sort();
        let _ = fs::write(&list_path, list_lines.join("\n"));
        vfx_info(&format!(
            "Vanilla extract: {} requested assets, {} dependencies kept on disk for schema resolution",
            requested.len(),
            dependencies
        ));
    }

    let assets = requested;

    progress.emit(VfxPipelineProgress {
        stage: "Extract Vanilla Assets".to_string(),
        step: 4,
        current: 1,
        total: 1,
        message: format!("Extracted {} vanilla assets", assets.len()),
    });

    Ok(assets)
}

/// Matches extracted vanilla paths against requested package paths so Content/ and Marvel/Content/ both resolve via /Game/.
fn filter_extracted_vanilla(base: &Path, assets: &[String], package_patterns: &[String]) -> (Vec<String>, Vec<String>) {
    let wanted: std::collections::HashSet<String> = package_patterns.iter().map(|p| p.to_lowercase()).collect();
    let mut requested = Vec::new();
    let mut list_lines = Vec::new();
    for asset in assets {
        let relative = Path::new(asset)
            .strip_prefix(base)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| asset.clone());
        let rel_no_ext = relative.strip_suffix(".uasset").unwrap_or(&relative);
        if !wanted.contains(&to_package_path(rel_no_ext).to_lowercase()) {
            continue;
        }
        requested.push(asset.clone());
        list_lines.push(rel_no_ext.to_string());
    }
    (requested, list_lines)
}

/// Extract-dir path back to the UE package path the extractor filters on — the inverse of
/// the tool's ResolveGamePathToContent (`/Game/X` <-> `Marvel/Content/X`, other mounts as-is).
fn to_package_path(relative_path: &str) -> String {
    let p = relative_path.replace('\\', "/");
    let p = p.trim_start_matches('/');
    let lower = p.to_ascii_lowercase();
    if lower.starts_with("marvel/content/") {
        format!("/Game/{}", &p["Marvel/Content/".len()..])
    } else if lower.starts_with("content/") {
        format!("/Game/{}", &p["Content/".len()..])
    } else {
        format!("/{}", p)
    }
}

/// Comparison key for an asset: forward slashes, no extension, lowercased.
fn asset_key(relative_path: &str) -> String {
    let relative_path = relative_path.to_ascii_lowercase(); // stamp:skip pack manifest only
    let p = relative_path.replace('\\', "/");
    let p = p.strip_suffix(".uasset").unwrap_or(&p);
    p.trim_start_matches('/').to_lowercase()
}

/// Stage only `allowed` into a fresh dir — the packer packs whatever directory it is given.
/// Returns (stage dir, kept, dropped).
fn stage_allowed_assets(input_dir: &Path, allowed: &[String]) -> Result<(PathBuf, usize, usize), String> {
    use super::file_ops::find_pack_packages as find_uasset_paths; // stamp:skip packing only
    use std::collections::HashSet;

    let wanted: HashSet<String> = allowed.iter().map(|p| asset_key(p)).collect();
    let stage_dir = super::file_ops::create_step_directory("pack_stage")?;

    let mut uasset_paths = Vec::new();
    find_uasset_paths(input_dir, &mut uasset_paths)?;

    let mut staged = 0usize;
    let mut dropped = 0usize;
    // repakxtra: each folder is listed once, not once per asset in it (400 materials share one folder)
    let mut listings: std::collections::HashMap<PathBuf, Vec<String>> = std::collections::HashMap::new();

    for asset in &uasset_paths {
        let relative = asset
            .strip_prefix(input_dir)
            .map_err(|e| format!("[VFX] Failed to relativize {}: {}", asset.display(), e))?;

        if !wanted.contains(&asset_key(&relative.to_string_lossy())) {
            vfx_debug(&format!("Pack filter dropped: {}", relative.display()));
            dropped += 1;
            continue;
        }

        let dest = stage_dir.join(relative);
        let dest_dir = dest
            .parent()
            .ok_or_else(|| format!("[VFX] No parent for {}", dest.display()))?;
        fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

        // Stem plus a dot: keeps `Foo.m.ubulk`, leaves `Foo_01.uasset` alone.
        let stem = asset
            .file_stem()
            .ok_or_else(|| format!("[VFX] No file stem for {}", asset.display()))?
            .to_string_lossy()
            .to_string();
        let source_dir = asset
            .parent()
            .ok_or_else(|| format!("[VFX] No parent for {}", asset.display()))?;
        let prefix = format!("{}.", stem);

        if !listings.contains_key(source_dir) {
            let mut names = Vec::new();
            for entry in fs::read_dir(source_dir).map_err(|e| e.to_string())? {
                names.push(entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().to_string());
            }
            listings.insert(source_dir.to_path_buf(), names);
        }
        for name in &listings[source_dir] {
            // Name first: is_file hits the disk.
            if !name.starts_with(&prefix) {
                continue;
            }
            let path = source_dir.join(name);
            if !path.is_file() {
                continue;
            }
            // repakxtra: a hard link, not a copy: the packer only reads this folder, and nothing writes the update's
            // files again before it is deleted (a copy where a link cannot be made)
            let to = dest_dir.join(name);
            if to.exists() {
                continue; // staged by an asset whose name starts this one's (Foo and Foo.Bar): a copy onto its own link fails
            }
            if fs::hard_link(&path, &to).is_err() {
                fs::copy(&path, &to).map_err(|e| format!("[VFX] Failed to stage {}: {}", path.display(), e))?;
            }
        }

        staged += 1;
    }

    Ok((stage_dir, staged, dropped))
}

/// `allowed_assets`: the source mod's own assets, relative to the extract dir. Only these get packed.
pub async fn pack_to_iostore(
    tool_path: &Path,
    usmap_path: &str,
    input_dir: &str,
    output_base: &str,
    allowed_assets: Option<&[String]>,
    progress: &dyn VfxProgressSink,
) -> Result<String, String> {
    use super::file_ops::find_pack_packages as find_uasset_paths; // stamp:skip packing only
    let output_base = output_base.strip_suffix(".pak").or_else(|| output_base.strip_suffix(".utoc")).unwrap_or(output_base).to_string();

    progress.emit(VfxPipelineProgress {
        stage: "Creating IOStore bundle".to_string(),
        step: 8,
        current: 0,
        total: 1,
        message: "Writing the .utoc, .ucas and .pak".to_string(), // repakxtra: not the temp folder path, which ran off the row
    });

    // Checked before the manifest, so an empty pipeline output is not reported as a
    // manifest mismatch.
    let mut input_assets = Vec::new();
    find_uasset_paths(Path::new(input_dir), &mut input_assets)?;
    if input_assets.is_empty() {
        return Err(format!(
            "[VFX] Nothing to pack: no .uasset files in {}",
            input_dir
        ));
    }

    // repakxtra: what staging and the tool each took, in the log and (REPAKXTRA_TIMING set) on the console
    let mut clock = std::time::Instant::now();
    let mut lap = |what: &str| {
        let line = format!("[pack timing] {what}: {:.2} s", clock.elapsed().as_secs_f32());
        log::info!("{line}");
        if std::env::var_os("REPAKXTRA_TIMING").is_some() {
            eprintln!("{line}");
        }
        clock = std::time::Instant::now();
    };
    // An empty manifest means "no manifest" — packing nothing is never the intent.
    let pack_dir = match allowed_assets {
        Some(allowed) if !allowed.is_empty() => {
            let (stage_dir, staged, dropped) = stage_allowed_assets(Path::new(input_dir), allowed)?;
            vfx_info(&format!(
                "Pack manifest: {} of {} assets kept, {} left out (not in the source mod)",
                staged,
                staged + dropped,
                dropped
            ));
            if staged == 0 {
                return Err(
                    "[VFX] No packable assets matched the source mod manifest".to_string()
                );
            }
            stage_dir.to_string_lossy().to_string()
        }
        _ => {
            vfx_warn("No source mod manifest supplied; packing the whole input directory");
            input_dir.to_string()
        }
    };

    // repakxtra: a hybrid mod's raw files (its .pak half: audio banks, configs) go along, into the companion .pak
    let mut raw = 0usize;
    for e in walkdir::WalkDir::new(input_dir).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        let x = e.path().extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        // packages are packed as such; uasset_list.txt is the pipeline's own list, never the mod's
        if ["uasset", "uexp", "ubulk", "uptnl", "umap"].contains(&x.as_str()) || e.file_name().eq_ignore_ascii_case("uasset_list.txt") {
            continue;
        }
        raw += 1;
        if pack_dir != input_dir {
            let rel = e.path().strip_prefix(input_dir).map_err(|e| e.to_string())?;
            let to = Path::new(&pack_dir).join(rel);
            fs::create_dir_all(to.parent().unwrap_or(Path::new(&pack_dir))).map_err(|e| e.to_string())?;
            fs::copy(e.path(), &to).map_err(|e| format!("[VFX] Could not stage {}: {e}", rel.display()))?;
        }
    }

    let mut uasset_files = Vec::new();
    find_uasset_paths(Path::new(&pack_dir), &mut uasset_files)?;

    if uasset_files.is_empty() {
        return Err("[VFX] No .uasset files found in input directory".to_string());
    }

    vfx_debug(&format!(
        "pack_to_iostore\n  input_dir: {}\n  pack_dir: {}\n  output_base: {}\n  usmap: {}\n  uasset_files: {}",
        input_dir,
        pack_dir,
        output_base,
        usmap_path,
        uasset_files.len()
    ));

    progress.emit(VfxPipelineProgress {
        stage: "Creating IOStore bundle".to_string(),
        step: 8,
        current: 0,
        total: 1,
        message: format!("Packing {} assets...", uasset_files.len()),
    });

    // Mirrors the legacy CLI `create_mod_iostore <output_base> <input_dir>` (compression
    // on by default). The CLI's `--usmap` flag was a no-op for packing (it matched no
    // option and was ignored), and the JSON handler takes no usmap, so it is dropped here.
    let request = VfxUatRequest {
        action: "create_mod_iostore",
        output_path: Some(output_base.clone()),
        input_dir: Some(pack_dir.clone()),
        compress: Some(true),
        parallel: Some(true), // repakxtra: the packing is the only work running then
        hybrid: (raw > 0).then_some(true),
        ..Default::default()
    };

    lap(&format!("stage {} packages", uasset_files.len()));
    let response = run_vfx_uat_request(tool_path, &request).await?;
    lap("the tool's pack");
    if !response.success {
        return Err(format!(
            "[VFX] create_mod_iostore failed: {}",
            response.message
        ));
    }

    progress.emit(VfxPipelineProgress {
        stage: "Creating IOStore bundle".to_string(),
        step: 8,
        current: 1,
        total: 1,
        message: "IOStore bundle created successfully".to_string(),
    });

    for ext in ["pak", "utoc", "ucas"] {
        let path = format!("{output_base}.{ext}");
        if !Path::new(&path).is_file() {
            return Err(format!("[VFX] Rebuilt bundle is missing .{ext}; the original mod was kept."));
        }
    }
    Ok(format!("{}.utoc", output_base))
}

/// Get asset class for multiple uasset files using UAssetTool's get_class action
/// Returns a map of file path -> class name (e.g., "MaterialInstanceConstant")
pub async fn get_asset_classes(
    tool_path: &Path,
    usmap_path: &str,
    uasset_paths: &[String],
    progress: &dyn VfxProgressSink,
) -> Result<std::collections::HashMap<String, String>, String> {
    use std::collections::HashMap;

    vfx_debug(&format!(
        "get_asset_classes\n  usmap: {}\n  files: {}",
        usmap_path,
        uasset_paths.len()
    ));

    progress.emit(VfxPipelineProgress {
        stage: "Scanning asset classes".to_string(),
        step: 0,
        current: 0,
        total: uasset_paths.len(),
        message: format!("Scanning {} assets...", uasset_paths.len()),
    });

    let mut class_map: HashMap<String, String> = HashMap::new();

    // Process in batches to avoid overwhelming the session
    let batch_size = 50;
    let batches: Vec<_> = uasset_paths.chunks(batch_size).collect();

    for (batch_idx, batch) in batches.iter().enumerate() {
        let request = VfxUatRequest {
            action: "get_class",
            file_paths: Some(batch.to_vec()),
            usmap_path: Some(usmap_path),
            ..Default::default()
        };

        if batch_idx % 5 == 0 || batch_idx == batches.len() - 1 {
            vfx_debug(&format!(
                "get_class batch {}/{}: {} files",
                batch_idx + 1,
                batches.len(),
                batch.len()
            ));
        }

        match run_vfx_uat_request(tool_path, &request).await {
            Ok(response) => {
                if response.success {
                    // Response data should be an object mapping file paths to class names
                    if let Some(data) = response.data {
                        if let Some(obj) = data.as_object() {
                            for (path, class_value) in obj {
                                if let Some(class_name) = class_value.as_str() {
                                    class_map.insert(path.clone(), class_name.to_string());
                                }
                            }
                        }
                    }
                } else {
                    vfx_warn(&format!(
                        "get_class batch {} warning: {}",
                        batch_idx + 1,
                        response.message
                    ));
                }
            }
            Err(e) => {
                vfx_error(&format!("get_class batch {} error: {}", batch_idx + 1, e));
            }
        }

        progress.emit(VfxPipelineProgress {
            stage: "Scanning asset classes".to_string(),
            step: 0,
            current: ((batch_idx + 1) * batch_size).min(uasset_paths.len()),
            total: uasset_paths.len(),
            message: format!(
                "Scanned {}/{} assets",
                (batch_idx + 1) * batch.len(),
                uasset_paths.len()
            ),
        });
    }

    vfx_info(&format!(
        "get_asset_classes complete: {} classes mapped",
        class_map.len()
    ));
    Ok(class_map)
}

/// Batch-detect asset types for multiple uasset files using UAssetTool's batch_detect action.
/// Returns a map of file path -> asset type
/// (e.g. "material_instance", "blueprint", "texture", "other").
pub async fn batch_detect_asset_types(
    tool_path: &Path,
    usmap_path: &str,
    uasset_paths: &[String],
    progress: &dyn VfxProgressSink,
) -> Result<std::collections::HashMap<String, String>, String> {
    use std::collections::HashMap;

    fn normalize_detected_type(asset_type: Option<&str>) -> String {
        let trimmed = asset_type.map(str::trim).unwrap_or("");
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("Unknown") {
            return "other".to_string();
        }

        if trimmed.eq_ignore_ascii_case("material_instance")
            || trimmed.eq_ignore_ascii_case("MaterialInstance")
            || trimmed.eq_ignore_ascii_case("MaterialInstanceConstant")
            || trimmed.eq_ignore_ascii_case("MaterialInstanceDynamic")
        {
            return "material_instance".to_string();
        }

        if trimmed.eq_ignore_ascii_case("blueprint")
            || trimmed.eq_ignore_ascii_case("BlueprintGeneratedClass")
            || trimmed.eq_ignore_ascii_case("CanvasPanelSlot")
        {
            return "blueprint".to_string();
        }

        "other".to_string()
    }

    vfx_debug(&format!(
        "batch_detect_asset_types\n  usmap: {}\n  files: {}",
        usmap_path,
        uasset_paths.len()
    ));

    progress.emit(VfxPipelineProgress {
        stage: "Detecting asset types".to_string(),
        step: 0,
        current: 0,
        total: uasset_paths.len(),
        message: format!("Detecting {} assets...", uasset_paths.len()),
    });

    let mut type_map: HashMap<String, String> = HashMap::new();

    // Keep requests bounded to avoid oversized request payloads.
    let batch_size = 100;
    let batches: Vec<_> = uasset_paths.chunks(batch_size).collect();

    for (batch_idx, batch) in batches.iter().enumerate() {
        let request = VfxUatRequest {
            action: "detect_type",
            file_paths: Some(batch.to_vec()),
            usmap_path: Some(usmap_path),
            ..Default::default()
        };

        vfx_debug(&format!(
            "batch_detect batch {}/{}: {} files",
            batch_idx + 1,
            batches.len(),
            batch.len()
        ));

        match run_vfx_uat_request(tool_path, &request).await {
            Ok(response) => {
                if response.success {
                    if let Some(data) = response.data {
                        if let Some(results) = data.get("results").and_then(|v| v.as_array()) {
                            for result in results {
                                let path = result
                                    .get("path")
                                    .and_then(|v| v.as_str())
                                    .map(|p| p.to_string());

                                if let Some(path) = path {
                                    let raw_asset_type =
                                        result.get("asset_type").and_then(|v| v.as_str());
                                    let normalized = normalize_detected_type(raw_asset_type);
                                    if raw_asset_type.is_none() {
                                        vfx_warn(&format!(
                                            "detect_type missing asset_type for path '{}' (normalized=other)",
                                            path
                                        ));
                                    }
                                    type_map.insert(path, normalized);
                                }
                            }
                        } else {
                            vfx_warn(&format!(
                                "detect_type batch {} missing data.results array",
                                batch_idx + 1
                            ));
                            vfx_debug(&format!("detect_type raw data: {}", data));
                        }
                    } else {
                        vfx_warn(&format!(
                            "detect_type batch {} returned no data",
                            batch_idx + 1
                        ));
                    }
                } else {
                    vfx_warn(&format!(
                        "detect_type batch {} warning: {}",
                        batch_idx + 1,
                        response.message
                    ));
                }
            }
            Err(e) => {
                vfx_error(&format!("detect_type batch {} error: {}", batch_idx + 1, e));
            }
        }

        progress.emit(VfxPipelineProgress {
            stage: "Detecting asset types".to_string(),
            step: 0,
            current: ((batch_idx + 1) * batch_size).min(uasset_paths.len()),
            total: uasset_paths.len(),
            message: format!(
                "Detected types for {}/{} assets",
                ((batch_idx + 1) * batch_size).min(uasset_paths.len()),
                uasset_paths.len()
            ),
        });
    }

    vfx_info(&format!(
        "batch_detect_asset_types complete: {} type mappings",
        type_map.len()
    ));
    Ok(type_map)
}

/// Check if an asset class is updatable (contains color parameters)
pub fn is_updatable_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "MaterialInstance"
            | "MaterialInstanceConstant"
            | "MaterialInstanceDynamic"
            | "blueprint"
            | "CanvasPanelSlot"
            | "BlueprintGeneratedClass"
            | "WidgetBlueprintGeneratedClass"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_repeated_decode_error_is_final() {
        use std::cell::Cell;
        let root = tempfile::tempdir().unwrap();
        let reason = "Unable to read beyond the end of the stream.";
        let batch = JsonBatchError { why: String::new(), errors: Some(vec![format!("NS_A.uasset: {reason}")]) };
        let calls = Cell::new(0);
        let failure = async || {
            calls.set(calls.get() + 1);
            Ok(VfxUatResponse { success: false, message: format!("Failed to convert to JSON: {reason}"), data: None })
        };
        let one = root.path().join("first/NS_A.json");
        let two = root.path().join("second/NS_A.json");
        assert!(matches!(reread_json_with(&one, Some(&batch), "NS_A.uasset", true, failure).await, JsonRead::Rejected));
        assert_eq!(calls.replace(0), 1);
        assert!(matches!(reread_json_with(&two, Some(&batch), "NS_A.uasset", false, failure).await, JsonRead::Rejected));
        assert_eq!(calls.replace(0), 2, "the other file with that name does not count as a previous reading");
        std::fs::write(root.path().join("blocked"), "file in the way").unwrap();
        let blocked = root.path().join("blocked/NS_A.json");
        assert!(matches!(reread_json_with(&blocked, Some(&batch), "NS_A.uasset", true, failure).await, JsonRead::Unavailable));
        assert_eq!(calls.get(), 0, "a failed probe rules out a permanent refusal");
        let read = async || Ok(VfxUatResponse { success: true, message: r#"{"Exports":[]}"#.into(), data: None });
        assert!(matches!(reread_json_with(&one, Some(&batch), "NS_A.uasset", false, read).await, JsonRead::Decoded(_)));
        let dead = async || Err("tool exited".into());
        assert!(matches!(reread_json_with(&one, Some(&batch), "NS_A.uasset", true, dead).await, JsonRead::Unavailable));
    }

    #[test]
    fn pack_stage_keeps_mixed_packages_and_map_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let keep = ["World.UMAP", "World.UEXP", "World.UBULK", "World.m.ubulk", "World.UPTNL", "Texture.UASSET"];
        for f in keep.iter().chain(["Other.uasset"].iter()) { fs::write(dir.path().join(f), f).unwrap(); }
        let (stage, count, dropped) = stage_allowed_assets(dir.path(), &["world.umap".into(), "texture.uasset".into()]).unwrap();
        assert_eq!((count, dropped), (2, 1));
        for f in keep { assert_eq!(fs::read(stage.join(f)).unwrap(), f.as_bytes()); }
        assert!(!stage.join("Other.uasset").exists());
    }

    #[test]
    fn a_package_naming_a_blueprint_class_or_user_struct_keeps_its_dependencies() {
        let dir = std::env::temp_dir().join(format!("xuat-schemas-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, body: &[u8]| { let p = dir.join(name); fs::write(&p, body).unwrap(); p };
        // a name map holds its strings length-prefixed: the marker is found inside it
        assert!(uses_outside_schemas(&file("bp.uasset", b"\x00\x18\x00\x00\x00BlueprintGeneratedClass\x00rest")));
        assert!(uses_outside_schemas(&file("uds.uasset", b"..UserDefinedStruct..")));
        assert!(uses_outside_schemas(&file("ude.uasset", b"..UserDefinedEnum..")));
        assert!(!uses_outside_schemas(&file("mi.uasset", b"MaterialInstanceConstant /Script/Engine Texture2D")));
        assert!(!uses_outside_schemas(&dir.join("missing.uasset")), "nothing extracted, nothing to add");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn to_package_path_maps_marvel_content_and_bare_content_to_game() {
        assert_eq!(to_package_path("Marvel/Content/Marvel/VFX/MI_A"), "/Game/Marvel/VFX/MI_A");
        assert_eq!(to_package_path("Content/Marvel/VFX/MI_A"), "/Game/Marvel/VFX/MI_A");
        assert_eq!(to_package_path("Marvel/Plugins/MarvelGAS/Content/A"), "/Marvel/Plugins/MarvelGAS/Content/A");
    }

    #[test]
    fn filter_extracted_vanilla_matches_content_request_against_marvel_content_output() {
        let base = Path::new("C:/cache/vanilla");
        let assets = vec![
            "C:/cache/vanilla/Marvel/Content/Marvel/VFX/MI_A.uasset".to_string(),
            "C:/cache/vanilla/Marvel/Content/Marvel/VFX/MI_Other.uasset".to_string(),
        ];
        let patterns = vec![to_package_path("Content/Marvel/VFX/MI_A")];
        let (req, list) = filter_extracted_vanilla(base, &assets, &patterns);
        assert_eq!(req, vec!["C:/cache/vanilla/Marvel/Content/Marvel/VFX/MI_A.uasset".to_string()]);
        assert_eq!(list, vec!["Marvel/Content/Marvel/VFX/MI_A".to_string()]);
    }
}
