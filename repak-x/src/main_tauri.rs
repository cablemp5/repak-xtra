// Tauri-based main.rs - React + Tauri implementation
// Original egui implementation backed up in src/egui_backup_original/

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod asset_explorer;
mod xtra_classify; // repakxtra: extra mod types, Project Galacta check
mod xtra_dupes; // repakxtra: same-content installs and Check Conflicts' Duplicates
mod xtra_respace; // repakxtra: data follows mods Repak X renamed (spaces to "_")
mod xtra_fingerprints; // repakxtra: and mods renamed or moved outside the app
mod xtra_tags; // repakxtra: tags by folder + name
mod xtra_unpacked; // repakxtra: a dropped archive is unpacked once
mod xtra_activity; // repakxtra: what changed before a crash (installs, on and off, updates)
mod xtra_ops; // repakxtra: game open, file in use, and name taken, one dialog each
mod xtra_made; // repakxtra: installed mods keep when they were made (the Needs VFX update check)
mod xtra_vfx_check; // repakxtra: Check for VFX update (built for this game version or an older one)
mod xtra_edition;
mod xtra_launch; // repakxtra: one pending launch_record restore at a time
#[cfg(windows)]
mod xtra_stretch;
#[cfg(windows)]
mod xtra_process; // repakxtra: a names-only snapshot for the game poll
mod xtra_snapshot; // repakxtra: mods folder snapshots (Setup > Snapshots)
mod xtra_snapshot_app; // repakxtra: the loadouts and settings in a snapshot
mod xtra_safety; // repakxtra: ban risk check (plugins and mods)
mod xtra_why; // repakxtra: Why isn't this mod working? (custom/WhyNotWorking.tsx)
mod xtra_cleanup; // repakxtra: Settings > Storage
mod xtra_setup; // repakxtra: Setup panel (signature bypass, Project Galacta)
mod xtra_project;
mod xtra_kit; // repakxtra: preview kit (previews on other PCs)
mod xtra_previews; // repakxtra: generated mod previews
mod xtra_viewer; // repakxtra: Rotate in 3D and the texture check (preview kit 19)
mod xtra_soundmerge; // repakxtra: Merge sounds, sound mods that share a bank in one pak with your picks
mod xtra_wem; // repakxtra: Wwise Vorbis encoder for the Sounds tab
mod xtra_sounds; // repakxtra: Sounds tab, replace hit, kill, announcer, and other game sounds
mod xtra_toggle; // repakxtra: several switches as one
mod xtra_trash; // repakxtra: undoable delete
mod xtra_capture; // repakxtra: capture preview in game
mod xtra_update; // repakxtra: updates from repakxtra's own releases
mod xtra_storage; // repakxtra: saved loadouts and settings shared with the dev copy
mod xtra_buildmark; // repakxtra: test and dev copies color their taskbar icon
mod xtra_opacity; // repakxtra: Settings > Interface > Window opacity
mod xtra_export; // repakxtra: export a loadout as a zip
mod xtra_shader_cache; // repakxtra: Settings, Clear shader cache
mod xtra_shortcut; // repakxtra: desktop shortcut
mod xtra_identity; // repakxtra: its own app identifier, beside Repak X
mod xtra_datadir; // repakxtra: its own data folder, %APPDATA%\repakxtra
mod xtra_crash; // repakxtra: crash facts for the setup report, crash suspects
mod xtra_crash_log; // repakxtra: the game's engine log in a crash folder, decrypted for Settings > Crash reports
mod xtra_broken; // repakxtra: mods that will not work in the installed game version
mod xtra_never_touch; // repakxtra: Blueprint, screen shake, and FOV slider mods the Mod Updater never touches
mod xtra_layout; // repakxtra: May crash from the game classes an update changed
mod xtra_nexus; // repakxtra: Nexus source from archive names
mod xtra_offfiles; // repakxtra: .pak.off files install like .pak
mod xtra_bundle; // repakxtra: a mod's pak/utoc/ucas found and moved as one set
mod xtra_copy;
mod xtra_journal; // repakxtra: a swap a crash cut short is put back at the next start
mod xtra_encrypt;
mod xtra_lock; // repakxtra: the game lock every mod change asks, Galacta Mode
mod xtra_look; // repakxtra: each file of a mod asked about once in a check of it
mod xtra_listed;
mod xtra_mutation;
mod xtra_unjudged;
mod xtra_updater; // repakxtra: applies an update without string-built shell commands
mod xtra_repair; // repakxtra: Settings > Check app files and Repair
mod xtra_migrate; // repakxtra: a zip copy's move to the installed copy (shortcuts, the old folder's note)
mod xtra_zip_move; // repakxtra: the zip copy's one move to the installed app, right after the old updater's update
mod xtra_conflicts; // repakxtra: conflict comparison by normalized asset path, cached file lists
mod xtra_container; // repakxtra: the check a decrypted mod passes before it goes in
mod xtra_idle; // repakxtra: the kept game lists give their memory back
mod xtra_iostore_read; // repakxtra: IoStore containers read directly (file lists, chunks, imports, textures)
mod xtra_pak_index; // repakxtra: .pak file lists read directly
mod xtra_pak_write; // repakxtra: and written directly
mod xtra_legacy; // repakxtra: loose files and legacy .pak mods installed as containers
mod xtra_unpack; // repakxtra: a container's packages written as loose files
mod xtra_details_direct; // repakxtra: a new mod's details off the native tool's lock
mod xtra_installs; // repakxtra: the game installs found, and the recommended one
mod xtra_heroes; // repakxtra: the hero and skin folder of an asset path
mod xtra_game_watch;
mod xtra_game; // repakxtra: the game update notice
mod xtra_role; // repakxtra: Claim role on cable's Discord card
mod xtra_extract; // repakxtra: unpacks only archives whose paths stay inside the output folder
mod xtra_library_files; // repakxtra: the part of a mod's file list the Library reads
mod xtra_details_cache; // repakxtra: the mod details cache kept between launches
mod xtra_vfx; // repakxtra: VFX fixing after game updates
mod xtra_vfx_inventory;
mod xtra_vfx_names;
mod xtra_moved_textures;
mod xtra_niagara; // repakxtra: the VFX Updater's Niagara step
mod xtra_scan_pass; // repakxtra: off-by-default, every Library check answered from one read of each mod, beside the scan
mod xtra_native_route; // repakxtra: Rust answers for Niagara files the game made unfixable (xtra_switches.rs)
mod xtra_switches; // repakxtra: whether the app's own update, scan, and preview code runs
mod xtra_old_layout; // repakxtra: whether a package is stored in an older game build's layout
mod xtra_anims; // repakxtra: animations in an older game build's layout
mod xtra_mesh; // repakxtra: mesh mods against the game's rebuilt skeletons
mod xtra_stamp; // repakxtra: what each update the Mod Updater made was built for
mod xtra_family; // repakxtra: which updates and originals are one mod
mod xtra_tables; // repakxtra: DataTable and StringTable mods carried onto the game's current tables
mod xtra_usmap_diff; // repakxtra: what each game patch moved, from the USMAPs
mod xtra_safe_off; // repakxtra: mods turned off because they can crash the game stay off
mod xtra_mi_layout; // repakxtra: the VFX Updater rewrites materials cooked in an older property layout
mod xtra_layout_write;
mod xtra_mi_read;
mod xtra_carry;
mod xtra_zen;
mod xtra_zen_write;
mod xtra_scan_checks; // repakxtra: the scan pass's checks of Blueprints, animations, and classes
mod xtra_scan_textures; // repakxtra: the scan pass's check of textures
mod xtra_scan_native; // repakxtra: behind xtra_switches.rs, the scan pass's answers saved as the Library's checks save theirs
mod xtra_asset_read;
mod xtra_preview_json;
mod xtra_preview_texture;
mod xtra_preview_mesh;
mod xtra_preview_anim;
mod xtra_preview_read;
mod xtra_preview_ko;
mod xtra_asset_answers;
mod xtra_asset_shaders;
#[cfg(test)]
mod xtra_asset_gate;
#[cfg(test)]
mod xtra_scan_whole;
mod xtra_update_types;
mod xtra_update_tables;
mod xtra_update_carry;
mod xtra_update_effect;
mod xtra_update_file;
#[cfg(test)]
mod xtra_update_gate;
mod xtra_native_mod;
mod xtra_vfx_engine;
mod xtra_container_write;
mod xtra_oodle;
mod xtra_uat_cli; // repakxtra: IoStore extracts through UAssetTool's parallel command line
mod xtra_stretch_hud;
mod xtra_stretch_view;
mod xtra_attack_defend;
mod xtra_mvp;
mod xtra_builtins; // repakxtra: built-in mods made from the game's own tables
mod xtra_ko; // repakxtra: the KO Editor's game files
mod xtra_json_bytes; // repakxtra: the Mod Updater's material JSON as raw bytes
mod xtra_galacta_cache; // repakxtra: the Galacta check, kept by file size and time
mod xtra_galacta; // repakxtra: the Project Galacta maker
mod xtra_parse_guard; // repakxtra: skips a mod whose details read ended the last run
mod character_data;
mod crash_monitor;
mod discord_presence;
mod hero_assets;
mod install_mod;
mod merge_command;
mod toast_events;
mod uasset_api_integration;
mod uasset_detection;
mod ui_log;
mod utils;
mod utoc_utils;
mod vfx_updater;

use log::{debug, error, info, warn};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use simplelog::{ColorChoice, CombinedLogger, Config, TermLogger, TerminalMode, WriteLogger};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Listener, Manager, State, Window};
use uasset_detection::{log_pak_textures, log_textures};
use utils::find_marvel_rivals;
use walkdir::WalkDir;

// ============================================================================
// STATE MANAGEMENT
// ============================================================================

struct WatcherState {
    watcher: Mutex<Option<RecommendedWatcher>>,
}

/// Crash monitoring state
struct CrashMonitorState {
    game_start_time: Mutex<Option<std::time::SystemTime>>,
    last_checked_crash: Mutex<Option<std::time::SystemTime>>,
}

/// Discord Rich Presence state
struct DiscordState {
    manager: discord_presence::SharedDiscordPresence,
}

fn default_theme() -> String {
    "dark".to_string()
}
fn default_accent() -> String {
    "red".to_string()
}
fn default_true() -> bool {
    true
}

fn default_launcher_type() -> String {
    "steam".to_string()
}

const ACCENT_PRESETS: &[(&str, &str)] = &[
    ("red", "#be1c1c"),
    ("blue", "#4a9eff"),
    ("purple", "#9c27b0"),
    ("green", "#4CAF50"),
    ("orange", "#ff9800"),
    ("pink", "#FF96BC"),
];

fn resolve_accent_name(color_str: &str) -> String {
    let lower = color_str.to_lowercase();
    match lower.as_str() {
        "red" | "#be1c1c" | "#d11f1f" | "repakred" => "red".to_string(),
        "blue" | "#4a9eff" => "blue".to_string(),
        "purple" | "#9c27b0" => "purple".to_string(),
        "green" | "#4caf50" => "green".to_string(),
        "orange" | "#ff9800" => "orange".to_string(),
        "pink" | "#ff96bc" => "pink".to_string(),
        _ => "red".to_string(), // Fallback to RepakRed
    }
}

fn deserialize_accent_color<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt: Option<String> = Option::deserialize(deserializer)?;
    let val = opt.unwrap_or_else(default_accent);
    Ok(resolve_accent_name(&val))
}

#[derive(Serialize, Deserialize)]
struct AppState {
    game_path: PathBuf,

    // Settings
    #[serde(default = "default_theme")]
    theme: String,
    #[serde(
        deserialize_with = "deserialize_accent_color",
        default = "default_accent"
    )]
    accent_color: String,
    #[serde(default = "default_true")] // repakxtra: on by default
    hide_suffix: bool,
    #[serde(default)] // repakxtra: off by default
    auto_open_details: bool,
    #[serde(default = "default_true")]
    show_hero_icons: bool,
    #[serde(default = "default_true")]
    show_mod_type: bool,
    #[serde(default)]
    show_experimental: bool,
    #[serde(default = "default_true")]
    auto_check_updates: bool,
    #[serde(default)]
    parallel_processing: bool,
    #[serde(default)] // repakxtra: off by default
    hold_to_delete: bool,
    #[serde(default = "default_true")]
    show_subfolder_mods: bool,
    #[serde(default)]
    bypass_game_running_lock: bool,
    #[serde(default)] // repakxtra: Galacta Mode (xtra_lock.rs), off by default
    galacta_mode: bool,
    #[serde(default = "default_true")] // repakxtra: the app's own scan, update, and preview code runs (xtra_switches.rs)
    fast_scans: bool,
    #[serde(default = "default_true")] // repakxtra: UAssetTool does what the app's own code declines (xtra_switches.rs)
    tool_fallback: bool,
    #[serde(default)]
    allow_mod_overwrite: bool,
    #[serde(default = "default_true")]
    enable_drp: bool,
    #[serde(default = "default_launcher_type")]
    launcher_type: String,
    #[serde(default = "default_true")]
    enable_animations: bool,
    #[serde(default = "xtra_opacity::full")] // repakxtra
    window_opacity: i32,

    custom_tag_catalog: Vec<String>,
    #[serde(default)]
    mod_tags: std::collections::HashMap<String, Vec<String>>,
    /// repakxtra: tags by folder + name (xtra_tags.rs); mod_tags above stays for older builds
    #[serde(default)]
    mod_tags_by_key: std::collections::HashMap<String, Vec<String>>,
    /// repakxtra: the mod_tags names already copied into mod_tags_by_key
    #[serde(default)]
    mod_tags_migrated: std::collections::BTreeSet<String>,
    /// repakxtra: each mod's stamp and file list hash, by mods folder and key, to find mods renamed outside the app
    /// (xtra_fingerprints.rs)
    #[serde(default)]
    mod_fingerprints: std::collections::BTreeMap<String, xtra_fingerprints::Prints>,
    /// repakxtra: the keys other installs' mods have, and the mods folder that was asked for (xtra_fingerprints.rs elsewhere)
    #[serde(skip)]
    away: Option<(String, std::collections::HashSet<String>)>,
    /// Last known crash folder name for detecting crashes from previous sessions
    #[serde(default)]
    last_known_crash_folder: Option<String>,
    /// repakxtra: when the newest crash folder known was made (Unix milliseconds): an older one is never news
    #[serde(default)]
    last_known_crash_created: Option<u64>,
    /// Cache for mod details to avoid redundant PAK opens (path -> (fingerprint, details))
    #[serde(skip)]
    mod_details_cache: std::collections::HashMap<PathBuf, (ModFingerprint, ModDetails)>,
}

/// `(mtime, len)` of a mod's `.pak` and its `.utoc`/`.ucas` siblings.
///
/// The `.pak` of an IoStore mod is a tiny stub whose mtime can survive a re-export
/// while the real content in the `.utoc`/`.ucas` changes, so the details cache has
/// to key on all three files rather than the `.pak` mtime alone.
type ModFingerprint = [Option<(std::time::SystemTime, u64)>; 3];

fn mod_fingerprint(path: &std::path::Path) -> ModFingerprint {
    mod_fingerprint_for(path, &crate::xtra_bundle::companion(path, "utoc"))
}

fn mod_fingerprint_for(path: &std::path::Path, utoc: &std::path::Path) -> ModFingerprint {
    let stat = |p: &std::path::Path| {
        crate::xtra_look::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok().map(|t| (t, m.len())))
    };
    let main = stat(path);
    [main, if path == utoc { main } else { stat(utoc) }, stat(&utoc.with_extension("ucas"))]
}

/// repakxtra: a mod renamed or moved since its details were read keeps them: with nothing cached at `path`, the one
/// cached entry with the same fingerprint (size and modified time, which a rename or move keeps) whose file is gone moves
/// to `path`. Two such entries (identical copies renamed at once) are read again instead.
fn adopt_moved_details(st: &mut AppState, path: &Path, print: &ModFingerprint) {
    if st.mod_details_cache.get(path).is_some_and(|(f, _)| f == print) || print.iter().all(Option::is_none) {
        return;
    }
    let mut gone = st.mod_details_cache.iter().filter(|(p, (f, _))| f == print && p.as_path() != path && !p.exists()).map(|(p, _)| p.clone());
    let (Some(old), None) = (gone.next(), gone.next()) else { return };
    st.mod_details_cache.remove(path); // what was cached here was another mod's (it was replaced)
    move_details(st, &old, path);
}

/// repakxtra: the cached details at `old` move to `new` (nothing cached there yet), named as compute_mod_details names it.
fn move_details(st: &mut AppState, old: &Path, new: &Path) {
    if st.mod_details_cache.contains_key(new) {
        return;
    }
    if let Some((f, mut d)) = st.mod_details_cache.remove(old) {
        d.mod_name = new.file_stem().and_then(|s| s.to_str()).unwrap_or("Unknown").to_string();
        st.mod_details_cache.insert(new.to_path_buf(), (f, d));
        xtra_details_cache::mark_dirty();
    }
}

/// repakxtra: after a whole scan, cached details follow the mods found renamed or moved (xtra_fingerprints.rs, also
/// while the app was closed: the saved cache keeps the entries of gone files). The rest stay in memory for
/// adopt_moved_details until the save loop finds them gone twice (15 s apart), and the saved copy leaves them out
/// (xtra_details_cache::save).
fn details_after_scan(state: &Mutex<AppState>, moved: &[(PathBuf, PathBuf)]) {
    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
    for (old, new) in moved {
        if !old.exists() {
            move_details(&mut st, old, new); // a replayed move whose old path holds another mod again: not that one's
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            game_path: PathBuf::new(),
            theme: default_theme(),
            accent_color: default_accent(),
            hide_suffix: default_true(),
            auto_open_details: false, // repakxtra
            show_hero_icons: default_true(),
            show_mod_type: default_true(),
            show_experimental: false,
            auto_check_updates: default_true(),
            parallel_processing: false,
            hold_to_delete: false, // repakxtra
            show_subfolder_mods: default_true(),
            bypass_game_running_lock: false,
            galacta_mode: false, // repakxtra
            fast_scans: default_true(), // repakxtra
            tool_fallback: default_true(), // repakxtra
            allow_mod_overwrite: false,
            enable_drp: default_true(),
            launcher_type: default_launcher_type(),
            enable_animations: default_true(),
            window_opacity: xtra_opacity::full(), // repakxtra
            custom_tag_catalog: Vec::new(),
            mod_tags: std::collections::HashMap::new(),
            mod_tags_by_key: Default::default(), // repakxtra
            mod_tags_migrated: Default::default(),
            mod_fingerprints: Default::default(),
            away: None,
            last_known_crash_folder: None,
            last_known_crash_created: None,
            mod_details_cache: std::collections::HashMap::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct ModFolder {
    id: String,
    name: String,
    enabled: bool,
    expanded: bool,
    color: Option<[u8; 3]>,
    /// Depth in folder hierarchy (0 = root, 1 = direct child, etc.)
    #[serde(default)]
    depth: usize,
    /// Parent folder ID (None = root folder, "_root" for root's direct children)
    #[serde(default)]
    parent_id: Option<String>,
    /// Is this the root folder (the ~mods directory itself)
    #[serde(default)]
    is_root: bool,
    /// Number of mods directly in this folder
    #[serde(default)]
    mod_count: usize,
}

/// Root folder info for hierarchy display
#[derive(Clone, Serialize, Deserialize)]
struct RootFolderInfo {
    /// The actual folder name (e.g., "~mods")
    name: String,
    /// Full path to the root folder
    path: String,
    /// Total number of mods in root (not in subfolders)
    direct_mod_count: usize,
    /// Total number of subfolders
    subfolder_count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct ModEntry {
    path: PathBuf,
    utoc_path: Option<PathBuf>,
    enabled: bool,
    custom_name: Option<String>,
    folder_id: Option<String>,
    custom_tags: Vec<String>,
    file_size: u64,
    modified_date: u64,
    priority: usize,
    // Character/skin info from character_data (dynamically looked up)
    character_name: Option<String>,
    skin_name: Option<String>,
    /// repakxtra: this scan could not relink (xtra_respace.rs), so loadouts do not either (loadoutStore.ts)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    relink_held: bool,
    /// repakxtra: where it was before a rename or move outside the app found in the last 7 days (xtra_fingerprints.rs),
    /// so loadout members and its Nexus source follow it (loadoutStore.ts, nexusSource.tsx)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relinked_from: Option<PathBuf>,
    /// repakxtra: every file of the mod by size and time (xtra_broken.rs notice_stamp), so the Library checks it again when
    /// only its .utoc or .ucas changed (brokenMods.ts useBrokenWatch)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    files_stamp: String,
}

// ============================================================================
// TAURI COMMANDS
// ============================================================================

fn get_mod_key(path: &std::path::Path) -> String {
    let mut name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    if name.ends_with(".bak_repak") {
        name = name.strip_suffix(".bak_repak").unwrap().to_string();
    }
    if name.ends_with("_disabled") {
        name = name.strip_suffix("_disabled").unwrap().to_string();
    }
    let patch = name.ends_with("_P");
    if patch {
        name = name.strip_suffix("_P").unwrap().to_string();
    }

    if let Some(idx) = name.rfind('_') {
        let suffix = &name[idx + 1..];
        // saved keys lost a run of nines with or without _P
        if crate::xtra_conflicts::is_rank_number(suffix) && (patch || suffix.bytes().all(|b| b == b'9')) {
            name.truncate(idx);
        }
    }

    name
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AccentColorPreset {
    name: String,
    hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppSettings {
    theme: String,
    accent_color: String,
    hide_suffix: bool,
    auto_open_details: bool,
    show_hero_icons: bool,
    show_mod_type: bool,
    show_experimental: bool,
    auto_check_updates: bool,
    parallel_processing: bool,
    hold_to_delete: bool,
    show_subfolder_mods: bool,
    bypass_game_running_lock: bool,
    #[serde(default)] // repakxtra
    galacta_mode: bool,
    #[serde(default = "default_true")] // repakxtra
    fast_scans: bool,
    #[serde(default = "default_true")] // repakxtra
    tool_fallback: bool,
    #[serde(default)]
    allow_mod_overwrite: bool,
    enable_drp: bool,
    launcher_type: String,
    #[serde(default = "default_true")]
    enable_animations: bool,
    #[serde(default = "xtra_opacity::full")] // repakxtra
    window_opacity: i32,
}

#[tauri::command]
async fn get_accent_presets() -> Result<Vec<AccentColorPreset>, String> {
    Ok(ACCENT_PRESETS
        .iter()
        .map(|(name, hex)| AccentColorPreset {
            name: name.to_string(),
            hex: hex.to_string(),
        })
        .collect())
}

#[tauri::command]
async fn get_app_settings(state: State<'_, Arc<Mutex<AppState>>>) -> Result<AppSettings, String> {
    Ok(app_settings(&state.lock().unwrap()))
}

fn app_settings(state: &AppState) -> AppSettings {
    AppSettings {
        theme: state.theme.clone(),
        accent_color: state.accent_color.clone(),
        hide_suffix: state.hide_suffix,
        auto_open_details: state.auto_open_details,
        show_hero_icons: state.show_hero_icons,
        show_mod_type: state.show_mod_type,
        show_experimental: state.show_experimental,
        auto_check_updates: state.auto_check_updates,
        parallel_processing: state.parallel_processing,
        hold_to_delete: state.hold_to_delete,
        show_subfolder_mods: state.show_subfolder_mods,
        bypass_game_running_lock: state.bypass_game_running_lock,
        galacta_mode: state.galacta_mode, // repakxtra
        fast_scans: state.fast_scans, // repakxtra
        tool_fallback: state.tool_fallback, // repakxtra
        allow_mod_overwrite: state.allow_mod_overwrite,
        enable_drp: state.enable_drp,
        launcher_type: state.launcher_type.clone(),
        enable_animations: state.enable_animations,
        window_opacity: xtra_opacity::clamp(state.window_opacity), // repakxtra
    }
}

/// Puts `settings` in the state and saves it. The state keeps what it had when the save fails.
fn change_settings(state: &mut AppState, settings: AppSettings, save: impl FnOnce(&AppState) -> std::io::Result<()>) -> Result<(), String> {
    let before = app_settings(state);
    set_settings(state, settings);
    if let Err(e) = save(state) {
        set_settings(state, before);
        return Err(e.to_string());
    }
    Ok(())
}

fn set_settings(state: &mut AppState, settings: AppSettings) {
    state.theme = settings.theme;
    state.accent_color = resolve_accent_name(&settings.accent_color);
    state.hide_suffix = settings.hide_suffix;
    state.auto_open_details = settings.auto_open_details;
    state.show_hero_icons = settings.show_hero_icons;
    state.show_mod_type = settings.show_mod_type;
    state.show_experimental = settings.show_experimental;
    state.auto_check_updates = settings.auto_check_updates;
    state.parallel_processing = settings.parallel_processing;
    state.hold_to_delete = settings.hold_to_delete;
    state.show_subfolder_mods = settings.show_subfolder_mods;
    state.bypass_game_running_lock = settings.bypass_game_running_lock;
    state.galacta_mode = settings.galacta_mode;
    state.fast_scans = settings.fast_scans;
    state.tool_fallback = settings.tool_fallback;
    state.allow_mod_overwrite = settings.allow_mod_overwrite;
    state.enable_drp = settings.enable_drp;
    state.launcher_type = settings.launcher_type;
    state.enable_animations = settings.enable_animations;
    state.window_opacity = xtra_opacity::clamp(settings.window_opacity);
}

#[tauri::command]
async fn save_app_settings(
    settings: AppSettings,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<(), String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let discord = window.state::<DiscordState>();
    let settings_clone = settings.clone();
    let mut state = state.lock().unwrap();

    let parallel = state.parallel_processing;
    change_settings(&mut state, settings, save_state)?;
    if state.parallel_processing != parallel {
        crate::xtra_previews::stop_kept(false); // repakxtra: the kept preview helpers end, the next run keeps them for the new time
    }
    crate::xtra_lock::settings(state.bypass_game_running_lock, state.galacta_mode); // repakxtra: the lock's own copy
    crate::xtra_switches::set_fast(state.fast_scans); // repakxtra
    crate::xtra_switches::set_fallback(state.tool_fallback); // repakxtra

    // Apply DRP immediately. The connect handshake can block for a while
    // (see discord_presence::connect), and this command's caller awaits the
    // result to know the setting was saved - so run it in the background
    // instead of stalling the Settings save on it.
    if state.enable_drp {
        let manager = discord.manager.clone();
        let theme_name = state.accent_color.clone();
        std::thread::spawn(move || {
            if !manager.is_connected() {
                if let Err(e) = manager.connect() {
                    warn!("Failed to connect Discord RPC: {}", e);
                }
            }
            manager.set_theme(&theme_name);
        });
    } else {
        if discord.manager.is_connected() {
            if let Err(e) = discord.manager.disconnect() {
                warn!("Failed to disconnect Discord RPC: {}", e);
            }
        }
    }

    let opacity = state.window_opacity; // repakxtra
    drop(state); // the style change waits on the window's thread, which may be waiting for this lock
    xtra_opacity::apply(window.app_handle(), opacity);

    // Emit settings changed event to all windows
    let _ = window.emit("settings_changed", &settings_clone);

    Ok(())
    }).await
}

/// Set parallel processing mode for batch operations
#[tauri::command]
async fn set_parallel_processing(
    enabled: bool,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    info!("set_parallel_processing called: enabled={}", enabled);
    let mut state = state.lock().unwrap();
    if state.parallel_processing != enabled {
        crate::xtra_previews::stop_kept(false); // repakxtra: as in save_app_settings
    }
    state.parallel_processing = enabled;
    save_state(&state).map_err(|e| e.to_string())?;
    Ok(())
}

/// Get current parallel processing setting
#[tauri::command]
async fn get_parallel_processing(state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    let state = state.lock().unwrap();
    Ok(state.parallel_processing)
}

#[tauri::command]
async fn get_game_path(state: State<'_, Arc<Mutex<AppState>>>) -> Result<String, String> {
    let state = state.lock().unwrap();
    Ok(state.game_path.to_string_lossy().to_string())
}

#[tauri::command]
async fn set_game_path(
    path: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<String, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let watcher_state = window.state::<WatcherState>();
    let input = PathBuf::from(&path);
    if !input.is_absolute() {
        return Err("Enter a full folder path, such as C:\\Games\\MarvelRivals.".to_string());
    }
    if !input.is_dir() {
        return Err(format!("Folder does not exist: {path}"));
    }
    let mods_path = xtra_setup::mods_folder_for(&input)?; // repakxtra: the install folder means its ~mods

    {
        let mut state = state.lock().unwrap();
        // repakxtra: a folder that could not be saved is not used either, so this run and the next agree
        let old = std::mem::replace(&mut state.game_path, mods_path.clone());
        xtra_fingerprints::leaving(&mut state, &old);
        if let Err(e) = save_state(&state) {
            state.game_path = old;
            return Err(format!("The game folder could not be saved, so it was not changed: {e}"));
        }
    }
    // repakxtra: the watcher follows the new folder. Without it the list does not refresh by itself, which the Logs say
    xtra_launch::recover(&mods_path);
    if let Err(e) = watch_mods_folder(&window, &mods_path, &watcher_state) {
        ui_log::warn("GamePath", format!("The mods folder is not watched, so changes made outside the app show after a refresh: {e}"));
    }
    Ok(mods_path.to_string_lossy().to_string()) // repakxtra: the folder actually stored
    }).await
}

/// repakxtra: `paks` picks one of xtra_game_installs, replacing the saved folder. Without it a single install is used
/// (`launcher` says whose), and with several nothing changes: `several` tells the caller to let the user pick.
#[tauri::command]
async fn auto_detect_game_path(
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
    replace: Option<bool>,
    paks: Option<String>,
) -> Result<serde_json::Value, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let watcher_state = window.state::<WatcherState>();
    let installs = find_marvel_rivals();
    let replace = replace == Some(true) || paks.is_some();
    let picked = match &paks {
        Some(p) => match installs.into_iter().find(|(path, _)| xtra_installs::same(path, Path::new(p))) {
            Some(found) => Some(found),
            None => return Err("That install was not found any more. Look again.".to_string()),
        },
        None if installs.len() > 1 => {
            let saved = state.lock().unwrap().game_path.clone();
            return Ok(serde_json::json!({ "path": saved.to_string_lossy(), "several": true }));
        }
        None => installs.into_iter().next(),
    };
    match picked {
        Some((game_root, launcher)) => {
            // game_path should be the ~mods directory (matching egui behavior)
            let mut mods_path = game_root.join("~mods");

            // repakxtra: a saved folder that still exists is never replaced without asking: it stays, and the found one
            // comes back as `found` for the caller to offer (replace: true is the yes)
            let saved = state.lock().unwrap().game_path.clone();
            if xtra_installs::same(&saved, &mods_path) {
                mods_path = saved.clone(); // the same folder, as it is saved (a junction stays one)
            }
            if !replace && !saved.as_os_str().is_empty() && saved.is_dir() && !xtra_installs::same(&saved, &mods_path) {
                ui_log::info("GamePath", format!("Kept the saved mods folder {} (found {})", saved.display(), mods_path.display()));
                return Ok(serde_json::json!({ "path": saved.to_string_lossy(), "found": mods_path.to_string_lossy() }));
            }

            // Create ~mods directory if it doesn't exist
            if !mods_path.exists() {
                if let Err(e) = std::fs::create_dir_all(&mods_path) {
                    let error_msg = format!("Failed to create ~mods directory: {}", e);
                    ui_log::error("GamePath", &error_msg);
                    toast_events::emit_game_path_failed(&window, &error_msg);
                    return Err(error_msg);
                }
                ui_log::info(
                    "GamePath",
                    format!("Created missing mods folder: {}", mods_path.display()),
                );
            }

            {
                let mut state = state.lock().unwrap();
                // repakxtra: a folder that could not be saved is not used either, so this run and the next agree
                let old = std::mem::replace(&mut state.game_path, mods_path.clone());
                xtra_fingerprints::leaving(&mut state, &old);
                if let Err(e) = save_state(&state) {
                    state.game_path = old;
                    return Err(format!("The game folder could not be saved, so it was not changed: {e}"));
                }
            }
            xtra_launch::recover(&mods_path);
            let _ = watch_mods_folder(&window, &mods_path, &watcher_state); // repakxtra: the watcher follows the new folder
            ui_log::success(
                "GamePath",
                format!("Detected Marvel Rivals mods folder: {}", mods_path.display()),
            );
            Ok(serde_json::json!({ "path": mods_path.to_string_lossy(), "launcher": launcher }))
        }
        None => {
            let error_msg = "Could not auto-detect Marvel Rivals installation".to_string();
            ui_log::error(
                "GamePath",
                "Could not auto-detect Marvel Rivals - set the mods folder manually in Settings",
            );
            // repakxtra: no toast here, the caller says it (first-launch setup shows "Not found yet" instead)
            Err(error_msg)
        }
    }
    }).await
}

#[tauri::command]
async fn start_file_watcher(
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
    watcher_state: State<'_, WatcherState>,
) -> Result<(), String> {
    let game_path = state.lock().unwrap().game_path.clone();
    watch_mods_folder(&window, &game_path, &watcher_state)
}

/// repakxtra: (re)starts the one folder watcher on this folder. The old watcher, and with it its debounce thread, is
/// dropped first, so a changed game path stops watching the old folder.
fn watch_mods_folder(window: &Window, game_path: &Path, watcher_state: &WatcherState) -> Result<(), String> {
    let mut watcher_guard = watcher_state.watcher.lock().unwrap();
    *watcher_guard = None;
    xtra_details_cache::mods_changed(); // another folder, or what changed while none was watched
    if !game_path.exists() {
        return Ok(()); // Can't watch non-existent path
    }

    // repakxtra: trailing-edge debounce. One reload 750 ms after the folder goes quiet, instead of the first event and then
    // one every 500 ms while a big file copies (each reload re-lists the library and restarts its background scans).
    let (tx, rx) = std::sync::mpsc::channel::<Event>();
    let (window_clone, root) = (window.clone(), game_path.to_path_buf());
    std::thread::spawn(move || {
        // Ends when the watcher (and with it the sender) is dropped
        while let Ok(first) = rx.recv() {
            let mut events = vec![first];
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(750)) {
                    Ok(more) => events.push(more),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            xtra_details_cache::mods_changed();
            let rename = xtra_toggle::single_rename(&events);
            let mut paths: Vec<_> = events.into_iter().flat_map(|e| e.paths).collect();
            paths.sort();
            paths.dedup();
            let changed_paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
            let changed_folders: Vec<String> = paths
                .iter()
                .filter_map(|p| p.parent())
                .map(|p| p.to_string_lossy().to_string())
                .collect::<std::collections::HashSet<_>>()
                .into_iter()
                .collect();
            let listing = xtra_listed::still(&root, &paths);
            window_clone
                .emit("mods_dir_changed", serde_json::json!({ "paths": changed_paths, "folders": changed_folders, "rename": rename, "listing": listing }))
                .unwrap_or_else(|e| error!("Failed to emit mods_dir_changed: {}", e));
        }
    });

    // the game's own files sit beside the mods folder: an update of them rebuilds the built-ins
    let paks = xtra_broken::paks_dir(game_path).filter(|p| p != game_path);
    let game = paks.clone().map(|p| (xtra_game_watch::follow(window.clone(), p.clone()), p));
    let watcher_result = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        match res {
            Ok(event) => {
                // We only care about Create, Remove, Rename, and Modify events (files and directories)
                if event.need_rescan() || matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)) {
                    let (mods, containers) = xtra_game_watch::route(&event, game.as_ref().map(|(_, p)| p.as_path()));
                    if let Some((tell, _)) = game.as_ref().filter(|_| containers) {
                        let _ = tell.send(());
                    }
                    if mods {
                        let _ = tx.send(event);
                    }
                }
            }
            Err(e) => error!("Watch error: {:?}", e),
        }
    });

    match watcher_result {
        Ok(mut watcher) => {
            if let Err(e) = watcher.watch(game_path, RecursiveMode::Recursive) {
                error!("Failed to watch game path: {}", e);
                return Err(e.to_string());
            }
            if let Some(Err(e)) = paks.map(|p| watcher.watch(&p, RecursiveMode::NonRecursive)) {
                warn!("The game's own files are not watched, so an update shows on the next focus: {e}");
            }
            info!("Started watching game path: {:?}", game_path);
            *watcher_guard = Some(watcher);
            Ok(())
        }
        Err(e) => {
            error!("Failed to create watcher: {}", e);
            Err(e.to_string())
        }
    }
}

// A complete scan of a different folder cannot tell us which test files are missing.
fn crash_test_mods(state: &Arc<Mutex<AppState>>, expected: &Path) -> Result<Vec<ModEntry>, String> {
    let root = state.lock().unwrap().game_path.clone();
    if root != expected && !matches!((root.canonicalize(), expected.canonicalize()), (Ok(a), Ok(b)) if a == b) {
        return Err(format!("Select the original mods folder in Settings > General, then try again: {}", expected.display()));
    }
    // Walk with the saved spelling so every returned path uses the same prefix as the test.
    let saved = expected.to_path_buf();
    if !saved.is_dir() { return Err("The original mods folder is unavailable. Check the folder and try again.".into()); }
    let (mods, _) = walk_mods(state, &saved, None, &|_| (), &|| false, true)?;
    if !saved.is_dir() || state.lock().unwrap().game_path != root { return Err("The mods folder changed. Try again.".into()); }
    Ok(mods)
}

#[tauri::command]
async fn get_pak_files(updater_list: Option<bool>, test_root: Option<PathBuf>, listing: Option<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<ModEntry>, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    if let Some(expected) = test_root {
        return crash_test_mods(&state, &expected);
    }
    let stop = xtra_vfx::list_stop();
    let stop = || updater_list == Some(true) && stop(); // repakxtra
    let Some(listing) = listing else { return list_mods(&state, &|_| (), &stop) };
    let game_path = state.lock().unwrap().game_path.clone();
    let (mods, walked) = list_walked(&state, &game_path, &|_| (), &stop)?;
    xtra_listed::keep(listing, game_path, walked);
    Ok(mods)
    }).await
}

/// repakxtra: the mod list. When another window's scan changed the records during the walk, nothing follows from it and
/// nothing would ask again, so it walks once more. That list is used only when it followed: it reads the same folder, and
/// relink refuses it when a mod change ran since the first walk began or another folder was picked. Else the first one
/// stands, held, as before (it is what its caller asked for: an install's "before" list). `at` is told each step (a test's
/// other window).
fn list_mods(state: &Arc<Mutex<AppState>>, at: &dyn Fn(ListStep), stop: &dyn Fn() -> bool) -> Result<Vec<ModEntry>, String> {
    let game_path = state.lock().unwrap().game_path.clone(); // copied, so the walk never holds up other commands
    list_walked(state, &game_path, at, stop).map(|(mods, _)| mods)
}

/// repakxtra: list_mods, and the files the list is made of when nothing waits for a later one.
fn list_walked(state: &Arc<Mutex<AppState>>, game_path: &PathBuf, at: &dyn Fn(ListStep), stop: &dyn Fn() -> bool) -> Result<(Vec<ModEntry>, Option<xtra_listed::Walked>), String> {
    let (mut mods, mut walk) = walk_mods(state, game_path, None, at, stop, false)?;
    if let Walk::Outdated(era) = walk {
        at(ListStep::Again);
        if let Ok((again, followed @ Walk::Followed(_))) = walk_mods(state, game_path, Some(era), at, stop, false) {
            (mods, walk) = (again, followed);
        }
    }
    if stop() { return Err(xtra_vfx::LIST_PAUSED.into()); }
    Ok((mods, if let Walk::Followed(walked) = walk { walked } else { None }))
}

/// repakxtra: a step of list_mods.
#[derive(PartialEq, Clone, Copy)]
enum ListStep {
    Begins,
    Walked,
    Again,
}

/// repakxtra: what became of a walk: tags, previews, and loadouts follow it (with its files, unless one is a link), they wait for a later one, or they wait because
/// another scan's records are newer (with the mutation era the walk began in, which is still the one now).
enum Walk {
    Followed(Option<xtra_listed::Walked>),
    Held,
    Outdated(u64),
}

/// repakxtra: the mods in `game_path`. `since`: the era the walk this one repeats began in.
fn walk_mods(state: &Arc<Mutex<AppState>>, game_path: &PathBuf, since: Option<u64>, at: &dyn Fn(ListStep), stop: &dyn Fn() -> bool, require_complete: bool) -> Result<(Vec<ModEntry>, Walk), String> {
    let scan_started = std::time::Instant::now();

    info!("Loading mods from: {}", game_path.display());

    if game_path.as_os_str().is_empty() {
        if require_complete { return Err("Select the original mods folder before restoring mods.".into()); }
        return Ok((Vec::new(), Walk::Followed(None))); // repakxtra: no game folder yet (a first launch): no mods, not an error toast
    }
    if !game_path.exists() {
        ui_log::error(
            "Mods",
            format!("Mods folder does not exist: {}", game_path.display()),
        );
        return Err(format!("Game path does not exist: {}", game_path.display()));
    }

    // game_path IS the ~mods directory (matching egui behavior)
    let mut mods = Vec::new();

    // Scan root ~mods directory and all subdirectories recursively (no depth limit)
    let mut walk_failed = false; // repakxtra: a folder it could not read hides mods, so nothing relinks then
    at(ListStep::Begins); // repakxtra
    let era = since.or_else(crate::xtra_mutation::era); // repakxtra: and any mod change during the walk (none before it counts)
    let seen = crate::xtra_fingerprints::records(game_path, state); // repakxtra: and any other scan's
    // repakxtra: each file's size and dates as the walk passed it (no disk call, the folder listing has them), by its name in any case
    let name = xtra_listed::name;
    let mut walked = xtra_listed::Walked::new();
    let mut links = false; // repakxtra: what a link points at can change with no word here
    for entry in WalkDir::new(&game_path).into_iter().filter_entry(crate::xtra_bundle::library_walk) /* repakxtra */.filter_map(|e| e.map_err(|_| walk_failed = true).ok()) {
        if stop() { return Err(xtra_vfx::LIST_PAUSED.into()); }
        // repakxtra: a .pak.off set (RivalsFPS's off state) becomes this app's off state here, so every feature knows it
        let adopted = entry.file_type().is_file().then(|| crate::xtra_offfiles::adopt(entry.path())).flatten();
        let path = adopted.as_deref().unwrap_or(entry.path());

        // Skip directories themselves (repakxtra: the walk already knows, no extra disk stat per file)
        if entry.file_type().is_dir() || crate::xtra_builtins::is_own(path) {
            continue; // repakxtra: and this app's own built-ins, which are its built-in rows
        }
        match entry.metadata().ok().filter(|m| m.is_file()) { // repakxtra: a link says nothing of its file
            Some(m) => { walked.insert(name(path), (path.to_path_buf(), m)); }
            None => links = true,
        }

        let ext = path.extension().and_then(|s| s.to_str());

        // Check for .pak, .bak_repak, and .pak_disabled files
        if ext == Some("pak") || ext == Some("bak_repak") || ext == Some("pak_disabled") {
            let is_enabled = ext == Some("pak");

            // Determine which folder this mod is in
            let root_folder_name = game_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("~mods")
                .to_string();

            // Determine folder_id based on relative path from game_path
            let folder_id = if let Some(parent) = path.parent() {
                if parent == game_path || crate::xtra_builtins::in_folder(path) { // repakxtra: another app's built-ins show at the top
                    // Mod is directly in root - use root folder name (e.g., "~mods")
                    Some(root_folder_name)
                } else {
                    // Mod is in a subfolder - use relative path from game_path as ID
                    parent
                        .strip_prefix(game_path)
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .ok()
                }
            } else {
                Some(root_folder_name)
            };

            debug!( // repakxtra: debug, one line per mod at every reload filled the log
                "Found PAK file: {} (enabled: {}, folder: {:?})",
                path.display(),
                is_enabled,
                folder_id
            );

            // Legacy and new suffixes use the same menu numbers. The UI reads a leading !
            // (Special) from the path.
            let priority = crate::xtra_conflicts::displayed(crate::xtra_conflicts::rank_of(path).1);

            let custom_tags = Vec::new(); // repakxtra: filled after the walk, once tags have followed renamed mods

            mods.push(ModEntry {
                path: path.to_path_buf(),
                utoc_path: None, // repakxtra: this, the size, and the date are filled after the walk
                enabled: is_enabled,
                custom_name: crate::xtra_builtins::in_folder(path).then(|| crate::xtra_builtins::shown_name(path)).flatten(), // repakxtra
                folder_id,
                custom_tags,
                file_size: 0,
                modified_date: 0,
                priority,
                character_name: None,
                skin_name: None,
                relink_held: false,
                relinked_from: None,
                files_stamp: String::new(), // repakxtra: filled after the walk
            });
        }
    }

    // repakxtra: tags, previews, and install records follow mods Repak X renamed with "_" for spaces, and mods renamed or
    // moved outside the app (xtra_fingerprints.rs)
    if walk_failed {
        if require_complete { return Err("A folder could not be read. Check access to the mods folder and try again.".into()); }
        log::warn!("[relink] skipped: a folder in the mods folder could not be read");
    }
    let paths: Vec<PathBuf> = mods.iter().map(|m| m.path.clone()).collect();
    at(ListStep::Walked);
    // repakxtra: each file asked once, for the stamps and the list
    let facts = std::cell::OnceCell::new();
    let facts = || facts.get_or_init(|| if stop() { Vec::new() } else { crate::xtra_scan_pass::look(&paths, |p| crate::xtra_fingerprints::Facts::of(p)) });
    let stamps = || facts().iter().map(|f| f.stamp()).collect();
    let relinked = !walk_failed && crate::xtra_respace::relink(game_path, &paths, &stamps, state, era, seen.clone(), stop);
    let mut stamp_parts = crate::xtra_broken::Parts::default(); // repakxtra: notice_stamp_in, one read per folder
    for (m, f) in mods.iter_mut().zip(facts()) {
        if stop() { return Err(xtra_vfx::LIST_PAUSED.into()); }
        // of one switched, renamed, or moved since the walk, or right now (its container goes first): what the walk saw
        let gone = |p: &Path| walked.get(&name(p)).filter(|(p, _)| !p.exists()).map(|(_, w)| w);
        let side = |ext: &str| { let p = crate::xtra_bundle::companion(&m.path, ext); gone(&p).map(|w| w.len()).map(|n| (p, n)) };
        let pak = f.pak.as_ref().or_else(|| gone(&m.path));
        let (utoc, ucas) = (f.utoc().or_else(|| Some(side("utoc")?.0)), f.ucas_len().or_else(|| Some(side("ucas")?.1)));
        m.utoc_path = utoc; // keeps dots in the name
        m.file_size = ucas.unwrap_or(pak.map_or(0, |m| m.len()));
        // the later of created and modified: a copy into ~mods keeps the archive's old modified date, but its created
        // date is the install, so Newest First puts a fresh install on top
        let at = pak.and_then(|m| m.modified().ok().map(|t| m.created().map_or(t, |c| c.max(t))));
        m.modified_date = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        m.files_stamp = crate::xtra_broken::notice_stamp_in(&m.path, "", &mut stamp_parts); // repakxtra: each folder read once
    }
    let unhashed = crate::xtra_fingerprints::unhashed;
    // a change running when the walk began (no era) never relinks, so nothing would come of another walk
    let outdated = era.filter(|_| {
        !relinked
            && !walk_failed
            && crate::xtra_mutation::era() == era
            && state.lock().unwrap().game_path == *game_path
            && unhashed(&crate::xtra_fingerprints::records(game_path, state)) != unhashed(&seen)
    });
    {
        // tags as they are now: this scan or another one running beside it (VFX Updater, Galacta) may have moved some
        let from = crate::xtra_fingerprints::relinked_from(game_path, &paths, state);
        let s = state.lock().unwrap();
        for (m, from) in mods.iter_mut().zip(from) {
            m.custom_tags = xtra_tags::of(&s, &m.path);
            m.relink_held = !relinked;
            m.relinked_from = from;
        }
    }

    let enabled = mods.iter().filter(|m| m.enabled).count();
    ui_log::info(
        "Mods",
        format!(
            "Scanned {} mod(s) - {} enabled, {} disabled ({}ms)",
            mods.len(),
            enabled,
            mods.len() - enabled,
            scan_started.elapsed().as_millis()
        ),
    );
    let walk = if relinked { Walk::Followed((!links).then_some(walked)) } else { outdated.map_or(Walk::Held, Walk::Outdated) };
    Ok((mods, walk))
}

#[tauri::command]
async fn get_pak_files_in_folder(
    folder_path: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<ModEntry>, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let state = state.lock().unwrap();
    let game_path = &state.game_path;
    let folder = PathBuf::from(&folder_path);

    info!("Loading mods from folder: {}", folder.display());

    if !folder.exists() {
        return Err(format!("Folder does not exist: {}", folder.display()));
    }

    let mut mods = Vec::new();
    let mut stamp_parts = crate::xtra_broken::Parts::default(); // repakxtra: notice_stamp_in, one read per folder

    // Scan only the specified folder (non-recursive for performance)
    for entry in WalkDir::new(&folder)
        .max_depth(1) // Only scan this folder, not subdirectories
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();

        // Skip directories themselves
        if path.is_dir() {
            continue;
        }

        let ext = path.extension().and_then(|s| s.to_str());

        // Check for .pak, .bak_repak, and .pak_disabled files
        if ext == Some("pak") || ext == Some("bak_repak") || ext == Some("pak_disabled") {
            let is_enabled = ext == Some("pak");
            let utoc_path = Some(crate::xtra_bundle::companion(&path, "utoc")).filter(|p| p.exists()); // repakxtra: keeps dots in the name

            // Determine which folder this mod is in
            let root_folder_name = game_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("~mods")
                .to_string();

            // Determine folder_id based on relative path from game_path
            let folder_id = if let Some(parent) = path.parent() {
                if parent == game_path {
                    Some(root_folder_name)
                } else {
                    parent
                        .strip_prefix(game_path)
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .ok()
                }
            } else {
                Some(root_folder_name)
            };

            let ucas_path = crate::xtra_bundle::companion(path, "ucas"); // repakxtra
            let file_size = if ucas_path.exists() {
                std::fs::metadata(&ucas_path).map(|m| m.len()).unwrap_or(0)
            } else {
                std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
            };

            let modified_date = std::fs::metadata(path)
                // repakxtra: the later of created and modified: a copy into ~mods keeps the archive's old modified date,
                // but its created date is the install, so Newest First puts a fresh install on top
                .and_then(|m| m.modified().map(|t| m.created().map_or(t, |c| c.max(t))))
                .and_then(|t| {
                    t.duration_since(std::time::UNIX_EPOCH)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
                })
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let priority = crate::xtra_conflicts::displayed(crate::xtra_conflicts::rank_of(path).1); // repakxtra

            let custom_tags = xtra_tags::of(&state, path); // repakxtra: by folder + name

            mods.push(ModEntry {
                path: path.to_path_buf(),
                utoc_path,
                enabled: is_enabled,
                custom_name: None,
                folder_id,
                custom_tags,
                file_size,
                modified_date,
                priority,
                character_name: None,
                skin_name: None,
                relink_held: false,
                relinked_from: None,
                files_stamp: crate::xtra_broken::notice_stamp_in(path, "", &mut stamp_parts), // repakxtra
            });
        }
    }

    info!("Found {} mod(s) in folder", mods.len());
    Ok(mods)
    }).await
}

#[tauri::command]
/// The seven priorities use increasing patch orders. Zero is Unranked (no suffix). `special` sets
/// or clears only the leading ! (Special), None keeps it (xtra_conflicts::priority_stem). Returns the mod's path after.
async fn set_mod_priority(
    mod_path: String,
    priority: usize,
    special: Option<bool>,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<String, String> {
    crate::xtra_builtins::fixed_place(Path::new(&mod_path))?; // repakxtra
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let path = PathBuf::from(&mod_path);
    let Some(planned_path) = priority_target_path(&path, priority, special)? else {
        return Ok(mod_path); // No change
    };
    if planned_path.exists() {
        return Err("A mod with this priority already exists".to_string());
    }
    crate::xtra_lock::change(&[&path, &planned_path])?; // repakxtra: before the previews move (rename_priority asks again)
    let game_path = {
        let state_guard = state.lock().unwrap();
        state_guard.game_path.clone()
    };
    let old_preview_key = crate::xtra_previews::mod_key(&path);
    let new_preview_key = crate::xtra_previews::mod_key(&planned_path);
    // Reserve and migrate previews BEFORE renaming the pak; roll back preview migration if pak rename fails
    let preview_hold = if old_preview_key != new_preview_key {
        Some(crate::xtra_previews::reserve_rename()?)
    } else {
        None
    };
    let preview_key_shared = preview_hold.is_some()
        && (another_mod_uses_key(&game_path, &path, &old_preview_key, crate::xtra_previews::mod_key)
            || xtra_fingerprints::is_name_away(&state.lock().unwrap(), &old_preview_key));
    let preview_migration = if let Some(ref hold) = preview_hold {
        crate::xtra_previews::migrate_key_with_hold(hold, &old_preview_key, &new_preview_key, preview_key_shared)?
    } else {
        None
    };

    let new_path = match rename_priority(&path, priority, special) {
        Ok(Some(p)) => p,
        Ok(None) => {
            if let Some(m) = preview_migration { m.rollback(); }
            return Ok(mod_path);
        }
        Err(e) => {
            if let Some(m) = preview_migration { m.rollback(); }
            return Err(e);
        }
    };

    // repakxtra: the cached details follow (a ! change keeps the files), and the tags (xtra_tags::renamed: by folder +
    // name, which a priority change keeps, the old map's names mirrored)
    {
        let mut state_guard = state.lock().unwrap();
        move_details(&mut state_guard, &path, &new_path);
        if xtra_tags::renamed(&mut state_guard, &path, &new_path, false) {
            let _ = save_state(&state_guard);
        }
    }

    Ok(new_path.to_string_lossy().into_owned())
}

/// repakxtra: true when another installed mod under `mods_dir` (other than `exclude`) shares `key`.
fn another_mod_uses_key(mods_dir: &Path, exclude: &Path, key: &str, key_fn: fn(&Path) -> String) -> bool {
    if !mods_dir.is_dir() {
        return false;
    }
    let excl = std::fs::canonicalize(exclude).ok();
    for entry in WalkDir::new(mods_dir).into_iter().filter_entry(|e| {
        !e.file_type().is_dir() || !e.file_name().to_str().is_some_and(|n| n.starts_with(".repakxtra-"))
    }).flatten() {
        if !entry.file_type().is_file() { continue }
        let p = entry.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".pak") || lower.ends_with(".bak_repak") || lower.ends_with(".pak_disabled")) {
            continue;
        }
        if p == exclude || excl.as_ref().is_some_and(|c| std::fs::canonicalize(p).ok().as_ref() == Some(c)) {
            continue;
        }
        if key_fn(p) == key {
            return true;
        }
    }
    false
}

/// repakxtra: computes the target path for a priority/Special change without mutating disk, or None when unchanged.
fn priority_target_path(path: &Path, priority: usize, special: Option<bool>) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Err("Mod file does not exist".to_string());
    }
    let file_name = path.file_name().and_then(|s| s.to_str()).ok_or("Invalid filename")?;
    let stem = crate::xtra_bundle::stem(file_name);
    let extension = &file_name[stem.len()..];
    if priority > 7 && !(special.is_some() && priority == crate::asset_explorer::mod_priority(stem)) {
        return Err("Choose a priority from 1 to 7 or leave the mod unranked.".into());
    }
    let new_stem = crate::xtra_conflicts::priority_stem(stem, priority, special);
    let mut new_path = path.with_file_name(format!("{new_stem}{extension}"));
    if extension == ".bak_repak" && crate::xtra_bundle::stem_of(&new_path) != new_stem { // X.pak off and unranked: X.pak.bak_repak is the mod X
        new_path = crate::xtra_bundle::companion(&path.with_file_name(format!("{new_stem}.pak")), "bak_repak");
    }
    if new_path == path {
        Ok(None)
    } else {
        Ok(Some(new_path))
    }
}

/// repakxtra: renames the mod and its .utoc/.ucas to the new priority, keeping its whole extension (.pak, .bak_repak,
/// .pak.bak_repak or .pak_disabled). The new path, or None when the name already is that priority.
fn rename_priority(path: &Path, priority: usize, special: Option<bool>) -> Result<Option<PathBuf>, String> {
    let Some(new_path) = priority_target_path(path, priority, special)? else {
        return Ok(None);
    };
    let path = path.to_path_buf();

    if new_path.exists() {
        return Err("A mod with this priority already exists".to_string());
    }
    // repakxtra: the pak and its .utoc/.ucas move as one set; a taken companion name or a locked file changes nothing
    rename_mod_files(&path, &new_path)?;
    Ok(Some(new_path))
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct InstallableModInfo {
    mod_name: String,
    mod_type: String,
    is_dir: bool,
    path: String,
    auto_to_repak: bool,
    /// Whether the mod contains any .uasset/.uexp/.ubulk/.umap files
    /// Used by frontend to lock/unlock certain toggles (e.g., fix texture only applies to uasset mods)
    contains_uassets: bool,
    /// Whether the mod contains any non-Unreal assets (audio, config, video)
    /// Used by frontend to identify Hybrid IOStore drop scenarios
    contains_raw_assets: bool,
    /// the pak's folder inside its archive, sent back with the row so two paks of one name stay apart
    variant: Option<String>,
    /// the archive as it was read, sent back with the row so Install takes no other one
    stamp: Option<String>,
}

#[tauri::command]
async fn parse_dropped_files(paths: Vec<String>, drop_id: Option<String>, window: Window) -> Result<Vec<InstallableModInfo>, String> {
    crate::blocking(move || tauri::async_runtime::block_on(read_dropped(paths, drop_id.unwrap_or_default(), window))).await // it unpacks and lists archives
}

async fn read_dropped(paths: Vec<String>, drop_id: String, window: Window) -> Result<Vec<InstallableModInfo>, String> {
    use crate::utils::get_current_pak_characteristics;

    // Emit start detection log
    let _ = window.emit("install_log", "[Detection] Starting UAssetAPI detection...");

    let mut mods = Vec::new();

    // Filter out .utoc and .ucas files - they will be handled with their .pak file
    let filtered_paths: Vec<String> = paths
        .into_iter()
        .filter(|p| {
            let path = PathBuf::from(p);
            if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                ext != "utoc" && ext != "ucas"
            } else {
                true
            }
        })
        .collect();

    for path_str in filtered_paths {
        let path = PathBuf::from(&path_str);
        let mut stamp = None;

        if !path.exists() {
            continue;
        }

        let mod_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown")
            .to_string();

        // Determine mod type, contains_uassets and contains_raw_assets flag
        let (mod_type, contains_uassets, contains_raw_assets) = if path.is_dir() {
            // First check if directory contains multiple PAK files - if so, process each PAK separately
            use walkdir::WalkDir;
            let mut pak_files = Vec::new();

            for entry in WalkDir::new(&path).into_iter().filter_map(|e| e.ok()) {
                let entry_path = entry.path();
                if let Some(ext) = entry_path.extension().and_then(|s| s.to_str()) {
                    if ext == "pak" {
                        pak_files.push(entry_path.to_path_buf());
                    }
                }
            }

            if pak_files.len() > 1 {
                // Multiple PAK files - process each separately
                let _ = window.emit(
                    "install_log",
                    format!(
                        "[Detection] Found {} PAK files in directory, processing each separately",
                        pak_files.len()
                    ),
                );

                for pak_file in pak_files {
                    let pak_mods = Box::pin(read_dropped(
                        vec![pak_file.to_string_lossy().to_string()],
                        drop_id.clone(),
                        window.clone(),
                    ))
                    .await?;
                    for pak_mod in pak_mods {
                        mods.push(pak_mod);
                    }
                }

                continue;
            } else if pak_files.len() == 1 {
                // Single PAK file in directory - process it directly (handles IoStore if present)
                let pak_file = &pak_files[0];
                let _ = window.emit(
                    "install_log",
                    format!(
                        "[Detection] Found single PAK in directory: {}",
                        pak_file.display()
                    ),
                );

                let pak_mods = Box::pin(read_dropped(
                    vec![pak_file.to_string_lossy().to_string()],
                    drop_id.clone(),
                    window.clone(),
                ))
                .await?;
                for pak_mod in pak_mods {
                    mods.push(pak_mod);
                }

                continue;
            }

            // No PAK files - analyze directory contents for loose assets
            let _ = window.emit(
                "install_log",
                "[Detection] No PAK files found, analyzing directory for loose assets...",
            );

            use crate::utils::collect_files;
            let mut all_files = Vec::new();
            if collect_files(&mut all_files, &path).is_ok() {
                let _ = window.emit(
                    "install_log",
                    format!(
                        "[Detection] Collected {} files from directory",
                        all_files.len()
                    ),
                );

                // Convert absolute paths to relative paths for proper classification
                // Strip the base directory path to get relative paths
                let content_files_relative: Vec<String> = all_files
                    .iter()
                    .filter_map(|p| {
                        p.strip_prefix(&path)
                            .ok()
                            .map(|rel| rel.to_string_lossy().to_string().replace('\\', "/"))
                    })
                    .collect();

                if !content_files_relative.is_empty() {
                    let _ = window.emit(
                        "install_log",
                        format!(
                            "[Detection] Processing {} files for classification",
                            content_files_relative.len()
                        ),
                    );

                    // Use detailed characteristics for proper classification (needs relative paths)
                    use crate::utils::get_pak_characteristics_detailed;
                    let characteristics =
                        get_pak_characteristics_detailed(content_files_relative.clone());
                    let mod_type = characteristics.mod_type.clone();

                    let _ = window.emit(
                        "install_log",
                        format!("[Detection] Detected mod type: {}", mod_type),
                    );

                    let all_files_absolute: Vec<String> = all_files
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect();
                    log_textures(&all_files_absolute, "Directory", |line| {
                        let _ = window.emit("install_log", line);
                    })
                    .await;

                    // Check if directory contains uasset files or raw assets
                    use crate::install_mod::{contains_raw_files, contains_uasset_files};
                    let has_uassets = contains_uasset_files(&all_files_absolute);
                    let has_raw_assets = contains_raw_files(&all_files_absolute);
                    let _ = window.emit(
                        "install_log",
                        format!(
                            "[Detection] Contains UAssets: {}, Raw: {}",
                            has_uassets, has_raw_assets
                        ),
                    );

                    (mod_type, has_uassets, has_raw_assets)
                } else {
                    ("Directory".to_string(), true, false) // Default to true for safety
                }
            } else {
                ("Directory".to_string(), true, false) // Default to true for safety
            }
        } else {
            // Get file extension
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase(); // repakxtra: Mod.ZIP too

            // Check if it's an archive file (zip, rar, 7z)
            if ext == "zip" || ext == "rar" || ext == "7z" {
                use walkdir::WalkDir;

                let _ = window.emit(
                    "install_log",
                    format!("[Detection] Archive detected: {} ({})", mod_name, ext),
                );

                // repakxtra: unpacked once, and the folder is kept for Install once read (xtra_unpacked)
                let temp_dir = crate::xtra_unpacked::unpack_for_drop(&path, &drop_id).ok();
                stamp = temp_dir.as_ref().map_or_else(|| crate::xtra_unpacked::stamp(&path), |t| t.stamp.clone());
                if let Some(ref temp) = temp_dir {
                    let temp_path = temp.dir.to_str().unwrap();

                    {
                        let _ = window
                            .emit("install_log", "[Detection] Archive extracted successfully");

                        // Look for PAK files in extracted content
                        let mut pak_files_in_archive = Vec::new();
                        for entry in WalkDir::new(temp_path).into_iter().filter_map(|e| e.ok()) {
                            let entry_path = entry.path();
                            if let Some(entry_ext) = entry_path.extension().and_then(|s| s.to_str())
                            {
                                if entry_ext == "pak" {
                                    pak_files_in_archive.push(entry_path.to_path_buf());
                                }
                            }
                        }
                        // repakxtra: a mod loader in the archive is Setup's, never a row. An archive of only loaders lists nothing
                        let paks_found = pak_files_in_archive.len();
                        pak_files_in_archive.retain(|p| !crate::xtra_setup::is_managed_loader(p));
                        if paks_found > 0 && pak_files_in_archive.is_empty() { temp.keep.set(false); continue; }

                        // repakxtra: with a loader left out, the rest lists by pak name as in a multi-pak archive (the install matches by it)
                        if pak_files_in_archive.len() > 1 || pak_files_in_archive.len() < paks_found {
                            // Multiple PAK files found in archive - analyze each separately
                            // All entries use the ORIGINAL ARCHIVE path so install side can re-extract
                            let _ = window.emit(
                                "install_log",
                                format!(
                                    "[Detection] Found {} PAK files in archive, analyzing each...",
                                    pak_files_in_archive.len()
                                ),
                            );

                            for pak_file_path in &pak_files_in_archive {
                                let pak_name = pak_file_path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Unknown")
                                    .to_string();
                                let _ = window.emit(
                                    "install_log",
                                    format!("[Detection] Analyzing PAK: {}", pak_name),
                                );

                                // Check for IoStore companions
                                let utoc = pak_file_path.with_extension("utoc");
                                let ucas = pak_file_path.with_extension("ucas");
                                let is_ios = utoc.exists() && ucas.exists();

                                let files_opt: Option<Vec<String>> = if is_ios {
                                    use crate::utoc_utils::read_utoc;
                                    let utoc_files: Vec<String> = read_utoc(&utoc)
                                        .iter()
                                        .map(|e| e.file_path.clone())
                                        .collect();
                                    if utoc_files.is_empty() {
                                        None
                                    } else {
                                        Some(utoc_files)
                                    }
                                } else {
                                    crate::xtra_details_direct::pak_names(&pak_file_path).ok()
                                    .filter(|f| !f.is_empty())
                                };

                                let mut pak_mod_type = "Archive".to_string();
                                let mut pak_has_uassets = false;
                                let mut pak_has_raw_assets = false;

                                if let Some(files) = files_opt {
                                    use crate::install_mod::{
                                        contains_raw_files, contains_uasset_files,
                                    };
                                    use crate::utils::get_pak_characteristics_detailed;
                                    let chars = get_pak_characteristics_detailed(files.clone());
                                    pak_mod_type = chars.mod_type.clone();
                                    pak_has_uassets = contains_uasset_files(&files);
                                    pak_has_raw_assets = contains_raw_files(&files);
                                }

                                let _ = window.emit(
                                    "install_log",
                                    format!(
                                        "[Detection] PAK {}: type={}, uassets={}",
                                        pak_name, pak_mod_type, pak_has_uassets
                                    ),
                                );

                                // Use original archive path - map_to_mods_internal will re-extract all PAKs
                                // Standalone PAKs (not IoStore) need repak/IoStore conversion
                                mods.push(InstallableModInfo {
                                    mod_name: pak_name,
                                    mod_type: pak_mod_type,
                                    is_dir: false,
                                    path: path_str.clone(),
                                    auto_to_repak: !is_ios,
                                    contains_uassets: pak_has_uassets,
                                    contains_raw_assets: pak_has_raw_assets,
                                    variant: crate::install_mod::variant_of(Path::new(temp_path), pak_file_path),
                                    stamp: stamp.clone(),
                                });
                            }
                            continue;
                        }

                        // Single PAK file or no PAK files - continue with existing logic
                        let found_pak = !pak_files_in_archive.is_empty();
                        if found_pak {
                            let entry_path = &pak_files_in_archive[0];

                            // Check if this is an IoStore package (has .utoc and .ucas companions)
                            let utoc_path = entry_path.with_extension("utoc");
                            let ucas_path = entry_path.with_extension("ucas");
                            let is_iostore = utoc_path.exists() && ucas_path.exists();

                            if is_iostore {
                                let _ = window.emit(
                                    "install_log",
                                    format!(
                                        "[Detection] IoStore package detected in archive: {}",
                                        mod_name
                                    ),
                                );
                            }

                            // Get file list - for IoStore, read from utoc directly (works with obfuscated mods);
                            // otherwise open PAK with AES key
                            let files: Option<Vec<String>> = if is_iostore {
                                use crate::utoc_utils::read_utoc;
                                let _ = window.emit(
                                    "install_log",
                                    "[Detection] Reading IoStore .utoc file for accurate file list",
                                );
                                let utoc_files: Vec<String> = read_utoc(&utoc_path)
                                    .iter()
                                    .map(|entry| entry.file_path.clone())
                                    .collect();
                                if utoc_files.is_empty() {
                                    None
                                } else {
                                    Some(utoc_files)
                                }
                            } else {
                                crate::xtra_details_direct::pak_names(&entry_path).ok()
                                .filter(|f| !f.is_empty())
                            };

                            if let Some(files) = files {
                                // Use detailed characteristics (same as get_mod_details)
                                use crate::utils::get_pak_characteristics_detailed;
                                let characteristics =
                                    get_pak_characteristics_detailed(files.clone());
                                let mod_type = characteristics.mod_type.clone();

                                let _ = window.emit(
                                    "install_log",
                                    format!("[Detection] Detected mod type: {}", mod_type),
                                );

                                log_pak_textures(&entry_path, &files, "Archive PAK", |line| {
                                    let _ = window.emit("install_log", line);
                                })
                                .await;

                                // Check if files contain uassets or raw assets
                                use crate::install_mod::{
                                    contains_raw_files, contains_uasset_files,
                                };
                                let has_uassets = contains_uasset_files(&files);
                                let has_raw_assets = contains_raw_files(&files);

                                mods.push(InstallableModInfo {
                                    mod_name,
                                    mod_type,
                                    is_dir: false,
                                    path: path_str,
                                    auto_to_repak: !is_iostore,
                                    contains_uassets: has_uassets,
                                    contains_raw_assets: has_raw_assets,
                                    variant: None,
                                    stamp,
                                });
                                continue;
                            }
                        }

                        // If no .pak files found, look for content folders with loose assets
                        if !found_pak {
                            let _ = window.emit("install_log", "[Detection] No PAK files found in archive, looking for content folders...");

                            use crate::utils::collect_files;

                            // Collect all files from the extracted archive
                            let mut all_files = Vec::new();
                            let temp_path_buf = PathBuf::from(temp_path);
                            if collect_files(&mut all_files, &temp_path_buf).is_ok() {
                                // Check if there are content files (.uasset, .uexp, .ubulk, etc.)
                                let content_files: Vec<String> = all_files
                                    .iter()
                                    .filter(|f| {
                                        if let Some(ext) = f.extension().and_then(|s| s.to_str()) {
                                            matches!(
                                                ext,
                                                "uasset" | "uexp" | "ubulk" | "bnk" | "wem"
                                            )
                                        } else {
                                            false
                                        }
                                    })
                                    .map(|p| p.to_string_lossy().to_string())
                                    .collect();

                                if !content_files.is_empty() {
                                    let _ = window.emit(
                                        "install_log",
                                        format!(
                                            "[Detection] Found {} content files in archive folder",
                                            content_files.len()
                                        ),
                                    );

                                    // Get mod type from content
                                    let mod_type =
                                        get_current_pak_characteristics(content_files.clone());

                                    log_textures(&content_files, "Archive folder", |line| {
                                        let _ = window.emit("install_log", line);
                                    })
                                    .await;

                                    // Check if content files contain uassets or raw assets
                                    use crate::install_mod::{
                                        contains_raw_files, contains_uasset_files,
                                    };
                                    let has_uassets = contains_uasset_files(&content_files);
                                    let has_raw_assets = contains_raw_files(&content_files);

                                    // Add as a directory mod (will be converted to IoStore)
                                    mods.push(InstallableModInfo {
                                        mod_name,
                                        mod_type,
                                        is_dir: true,
                                        path: path_str,
                                        auto_to_repak: false,
                                        contains_uassets: has_uassets,
                                        contains_raw_assets: has_raw_assets,
                                        variant: None,
                                        stamp,
                                    });
                                    continue;
                                }
                            }
                        }
                    }
                }

                // Fallback if extraction/analysis failed
                ("Archive".to_string(), true, false) // Default to true for safety
            } else if ext == "pak" {
                // Check if this is an IoStore package (has .utoc and .ucas companions)
                let utoc_path = path.with_extension("utoc");
                let ucas_path = path.with_extension("ucas");
                let is_iostore = utoc_path.exists() && ucas_path.exists();

                if is_iostore {
                    let _ = window.emit(
                        "install_log",
                        format!("[Detection] IoStore package detected: {}", mod_name),
                    );
                }

                // Read file list for mod type detection
                // For IoStore, read from utoc directly (works with obfuscated mods);
                // otherwise open PAK with AES key
                let mod_type = {
                    let files_and_key: Option<Vec<String>> = if is_iostore {
                        use crate::utoc_utils::read_utoc;
                        let _ = window.emit(
                            "install_log",
                            "[Detection] Reading IoStore .utoc file for accurate file list",
                        );
                        let utoc_files: Vec<String> = read_utoc(&utoc_path)
                            .iter()
                            .map(|entry| entry.file_path.clone())
                            .collect();
                        if utoc_files.is_empty() {
                            None
                        } else {
                            Some(utoc_files)
                        }
                    } else {
                        crate::xtra_details_direct::pak_names(&path).ok()
                        .filter(|f| !f.is_empty())
                    };

                    if let Some(files) = files_and_key {
                        // Use detailed characteristics (same as get_mod_details)
                        use crate::utils::get_pak_characteristics_detailed;
                        let characteristics = get_pak_characteristics_detailed(files.clone());
                        let mod_type = characteristics.mod_type.clone();

                        let _ = window.emit(
                            "install_log",
                            format!("[Detection] Detected mod type: {}", mod_type),
                        );

                        log_pak_textures(&path, &files, "PAK file", |line| {
                            let _ = window.emit("install_log", line);
                        })
                        .await;

                        // Check if files contain uassets or raw assets
                        use crate::install_mod::{contains_raw_files, contains_uasset_files};
                        let has_uassets = contains_uasset_files(&files);
                        let has_raw_assets = contains_raw_files(&files);

                        // Push this PAK mod and continue processing other files
                        mods.push(InstallableModInfo {
                            mod_name,
                            mod_type,
                            is_dir: false,
                            path: path_str,
                            auto_to_repak: !is_iostore,
                            contains_uassets: has_uassets,
                            contains_raw_assets: has_raw_assets,
                            variant: None,
                            stamp,
                        });
                        continue; // Continue to next file instead of returning
                    }

                    "PAK".to_string()
                };

                (mod_type, true, false) // Default to true for safety
            } else {
                ("Unknown".to_string(), true, false) // Default to true for safety
            }
        };

        // For .pak files, auto-enable repak UNLESS it's an IoStore package
        let is_pak = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pak"));
        let is_iostore_pkg =
            is_pak && path.with_extension("utoc").exists() && path.with_extension("ucas").exists();
        let auto_to_repak = is_pak && !is_iostore_pkg;

        mods.push(InstallableModInfo {
            mod_name,
            mod_type,
            is_dir: path.is_dir(),
            path: path_str,
            auto_to_repak,
            contains_uassets,
            contains_raw_assets,
            variant: None,
            stamp,
        });
    }

    Ok(mods)
}

#[derive(serde::Deserialize)]
struct ModToInstall {
    path: String,
    #[serde(rename = "mod_name", default)]
    mod_name: String,
    #[serde(rename = "customName")]
    custom_name: Option<String>,
    #[serde(rename = "toRepak")]
    to_repak: bool,
    #[serde(rename = "forceLegacy")]
    force_legacy: bool,
    /// Subfolder within the mods directory to install into (empty = root)
    #[serde(rename = "installSubfolder", default)]
    install_subfolder: String,
    /// Whether to include this mod in the installation (for multi-PAK selection)
    #[serde(default = "default_true")]
    enabled: bool,
    /// Enable IoStore obfuscation for this install (per-mod, not global)
    #[serde(default)]
    obfuscate: bool,
    /// Whether to generate a hybrid IOStore bundle (keeping raw assets)
    #[serde(default)]
    hybrid: bool,
    /// InstallableModInfo's variant
    #[serde(default)]
    variant: Option<String>,
    /// InstallableModInfo's stamp
    #[serde(default)]
    stamp: Option<String>,
}

/// The card row of one mod of a dropped path: the only row, else the one with its name and its folder in the archive.
fn row_of(rows: &[usize], mods: &[ModToInstall], name: &str, variant: Option<&str>) -> Option<usize> {
    match rows {
        [one] => Some(*one),
        _ => rows.iter().copied().find(|&i| mods[i].mod_name == name && mods[i].variant.as_deref() == variant),
    }
}

/// Refuses a name or folder typed for a row that would land outside the mods folder.
fn typed_ok(mods: &[ModToInstall]) -> Result<(), String> {
    for m in mods.iter().filter(|m| m.enabled) {
        if let Some(name) = m.custom_name.as_deref().filter(|n| !n.is_empty()) {
            crate::xtra_bundle::typed_name(name)?;
        }
        if !m.install_subfolder.is_empty() {
            crate::xtra_bundle::typed_folder(&m.install_subfolder)?;
        }
    }
    Ok(())
}

/// Refuses rows whose archive is no longer the one the install window read, so nothing it did not show installs.
fn changed_archive(mods: &[ModToInstall]) -> Result<(), String> {
    let read: std::collections::HashSet<(&str, &str)> = mods.iter().filter_map(|m| Some((m.path.as_str(), m.stamp.as_deref()?))).collect();
    for (path, stamp) in read {
        let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy();
        match xtra_unpacked::stamp(Path::new(path)) {
            Some(now) if now == stamp => {}
            Some(_) => return Err(format!("[changed] {name} changed while the Install window was open, so nothing was installed.")),
            None => return Err(format!("{name} is gone or cannot be read, so nothing was installed.")),
        }
    }
    Ok(())
}

/// A replaced mod gets the one mod of its archive. Several, also of one name in different folders, do not say which.
fn one_replacement(mods: &[crate::install_mod::InstallableMod]) -> Result<(), String> {
    if mods.len() > 1 {
        return Err("It holds several mods, so it is not clear which one replaces this one. Use Install for it instead. Nothing was changed.".into());
    }
    Ok(())
}

/// The main file of a container whose mod is switched off, whichever manager named it.
fn off_main(utoc: &Path) -> Option<PathBuf> {
    crate::xtra_bundle::other_mains(&crate::xtra_bundle::companion(utoc, "pak")).into_iter().next()
}

/// What the mod of a .pak or .utoc about to be copied lacks. Half a mod must never take a whole one's place.
fn missing_part(file: &Path) -> Option<String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let second = file.with_file_name(format!("{}_s1.ucas", file.file_stem().unwrap_or_default().to_string_lossy()));
    if second.is_file() && !second.with_extension("utoc").is_file() {
        return Some(format!("{name} keeps its files in more than one .ucas, which cannot be installed"));
    }
    let has = |x: &str| file.with_extension(x).is_file();
    let lacks = if file.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) {
        (!has("pak") && off_main(file).is_none()).then_some(".pak")
    } else {
        match (has("utoc"), has("ucas")) {
            (true, true) => None,
            (true, false) => Some(".ucas"),
            (false, true) => Some(".utoc"),
            _ if file.metadata().is_ok_and(|m| m.len() == 0) => Some(".utoc and .ucas"),
            // a .pak that is empty or only names a container's chunks has nothing of its own. One that cannot be read may be a whole mod
            _ => crate::xtra_pak_index::list(file, &crate::xtra_iostore_read::aes_key())
                .is_some_and(|l| l.files.iter().all(|f| crate::asset_explorer::is_metadata_path(&f.path)))
                .then_some(".utoc and .ucas"),
        }
    };
    lacks.map(|x| format!("{name} came without its {x}, so it is not a whole mod"))
}

/// Helper function to copy an IoStore bundle (.utoc/.ucas and .pak or .bak_repak) and recompress if needed
/// `rename_stem`, when set, is the new base name for every file in the bundle.
/// The .pak/.utoc/.ucas of one IoStore bundle must always share a stem, which is
/// the same rule `rename_mod` follows when renaming an installed mod.
fn copy_iostore_with_compression_check(
    utoc_src: &Path,
    output_dir: &Path,
    log: &dyn Fn(String),
    rename_stem: Option<&str>,
) -> Result<u32, String> {
    let utoc_name = utoc_src.file_name().unwrap();
    let ucas_src = utoc_src.with_extension("ucas");

    // Destination file names, honouring the rename when one was requested
    let dest_name = |src: &Path| -> PathBuf {
        match rename_stem {
            Some(stem) => {
                let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("");
                output_dir.join(format!("{}.{}", stem, ext))
            }
            None => output_dir.join(src.file_name().unwrap()),
        }
    };

    let utoc_dest = dest_name(utoc_src);
    let ucas_dest = dest_name(&ucas_src);

    let mut file_count = 0u32;

    // Also check for .pak or .bak_repak file (part of IoStore bundle)
    let pak_src = utoc_src.with_extension("pak");
    let bak_repak_src = off_main(utoc_src).unwrap_or_default();

    // Copy .pak if it exists
    if pak_src.exists() {
        let pak_dest = dest_name(&pak_src);
        if let Err(e) = std::fs::copy(&pak_src, &pak_dest) {
            warn!(
                "[QuickOrganize] Failed to copy {}: {}",
                pak_src.file_name().unwrap().to_string_lossy(),
                e
            );
            return Err(format!("The companion could not be copied: {e}"));
        } else {
            info!(
                "[QuickOrganize] Copied: {}",
                pak_src.file_name().unwrap().to_string_lossy()
            );
            log(format!(
                    "[QuickOrganize] Copied: {}",
                    pak_src.file_name().unwrap().to_string_lossy()
                ));
            file_count += 1;
        }
    }

    // Copy .bak_repak if it exists (disabled pak file)
    if bak_repak_src.exists() {
        let bak_repak_dest = dest_name(&bak_repak_src);
        if let Err(e) = std::fs::copy(&bak_repak_src, &bak_repak_dest) {
            warn!(
                "[QuickOrganize] Failed to copy {}: {}",
                bak_repak_src.file_name().unwrap().to_string_lossy(),
                e
            );
            return Err(format!("The companion could not be copied: {e}"));
        } else {
            info!(
                "[QuickOrganize] Copied: {}",
                bak_repak_src.file_name().unwrap().to_string_lossy()
            );
            log(format!(
                    "[QuickOrganize] Copied: {}",
                    bak_repak_src.file_name().unwrap().to_string_lossy()
                ));
            file_count += 1;
        }
    }

    // Check if the IoStore is compressed
    let is_compressed = match crate::xtra_details_direct::compressed(&utoc_src) {
        Ok(compressed) => compressed,
        Err(e) => {
            warn!(
                "[QuickOrganize] Failed to check IoStore compression for {}: {}",
                utoc_name.to_string_lossy(),
                e
            );
            // Assume compressed if we can't check, just copy
            true
        }
    };

    if is_compressed {
        // Already compressed, just copy
        info!(
            "[QuickOrganize] IoStore {} is already compressed, copying directly",
            utoc_name.to_string_lossy()
        );
        log(format!(
                "[QuickOrganize] Copying compressed IoStore: {}",
                utoc_name.to_string_lossy()
            ));

        std::fs::copy(utoc_src, &utoc_dest)
            .map_err(|e| format!("Failed to copy {}: {}", utoc_name.to_string_lossy(), e))?;
        std::fs::copy(&ucas_src, &ucas_dest).map_err(|e| {
            format!(
                "Failed to copy {}: {}",
                ucas_src.file_name().unwrap().to_string_lossy(),
                e
            )
        })?;

        file_count += 2; // Copied utoc + ucas
    } else {
        let squeezed = if crate::xtra_native_route::enabled() { squeeze_iostore(utoc_src, &utoc_dest) } else { Ok(false) };
        if let Ok(true) = squeezed {
            log(format!("[QuickOrganize] ✓ Recompressed: {}", utoc_name.to_string_lossy()));
            return Ok(file_count + 2);
        }
        // Not compressed, need to recompress with Oodle
        info!(
            "[QuickOrganize] IoStore {} is NOT compressed, recompressing with Oodle...",
            utoc_name.to_string_lossy()
        );
        log(format!(
                "[QuickOrganize] Recompressing uncompressed IoStore: {}",
                utoc_name.to_string_lossy()
            ));

        // First copy to destination
        std::fs::copy(utoc_src, &utoc_dest)
            .map_err(|e| format!("Failed to copy {}: {}", utoc_name.to_string_lossy(), e))?;
        std::fs::copy(&ucas_src, &ucas_dest).map_err(|e| {
            format!(
                "Failed to copy {}: {}",
                ucas_src.file_name().unwrap().to_string_lossy(),
                e
            )
        })?;

        file_count += 2; // Copied utoc + ucas

        // Now recompress in place
        match squeezed.and_then(|_| uasset_toolkit::recompress_iostore(&utoc_dest.to_string_lossy()).map_err(|e| e.to_string())) {
            Ok(_) => {
                info!(
                    "[QuickOrganize] Successfully recompressed IoStore: {}",
                    utoc_name.to_string_lossy()
                );
                log(format!(
                        "[QuickOrganize] ✓ Recompressed: {}",
                        utoc_name.to_string_lossy()
                    ));
            }
            Err(e) => {
                warn!(
                    "[QuickOrganize] Failed to recompress IoStore {}: {}",
                    utoc_name.to_string_lossy(),
                    e
                );
                log(format!(
                        "[QuickOrganize] Warning: Could not recompress {}: {}",
                        utoc_name.to_string_lossy(),
                        e
                    ));
                // Files are still copied, just not recompressed
            }
        }
    }

    Ok(file_count)
}

fn get_clean_base_name(filename: &str) -> String {
    let mut stem = filename;

    loop {
        let prev_stem = stem;
        for ext in &[".pak", ".pak_disabled", ".bak_repak", ".utoc", ".ucas"] {
            if stem.ends_with(ext) {
                stem = stem.strip_suffix(ext).unwrap();
            }
        }
        if stem == prev_stem {
            break;
        }
    }

    crate::xtra_conflicts::split_rank(stem).0.to_string()
}

/// Quick Organize: Simply copy/move files to a target folder without any repak processing
/// This is for organizing existing mod files into subfolders
/// Now also detects uncompressed IoStore bundles and recompresses them with Oodle
/// Preserves subfolder structure from archives and directories
///
/// `selections`, `renames` and `flatten` are optional so existing callers keep
/// their behaviour: install everything, keep original names, retain structure.
///   - `selections`: rel_paths (relative to the archive or folder root) to install.
///   - `renames`: rel_path -> new base name, applied to the whole bundle.
///   - `flatten`: drop the archive's internal folders and install side by side.
#[tauri::command]
async fn quick_organize(
    paths: Vec<String>,
    target_folder: String,
    selections: Option<Vec<String>>,
    renames: Option<std::collections::HashMap<String, String>>,
    flatten: Option<bool>,
    drop_id: Option<String>, // repakxtra: the drop whose unpacked archives it may read
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<Vec<PathBuf>, String> {
    if !target_folder.is_empty() {
        crate::xtra_bundle::typed_folder(&target_folder)?;
    }
    renames.iter().flat_map(|r| r.values()).try_for_each(|n| crate::xtra_bundle::typed_name(n))?;
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let state = state.inner().clone();
    crate::blocking(move || {
    let state_guard = state.lock().unwrap();
    let mod_directory = state_guard.game_path.clone();
    drop(state_guard);

    // The frontend reports the root folder using its actual on-disk name
    // (e.g. "~mods", but a manually-chosen mods folder can be named anything),
    // not always the literal string "~mods" - comparing against that literal
    // alone let a custom-named root install into a same-named subfolder of
    // itself instead of the root.
    let root_folder_name = mod_directory
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("~mods");

    // Determine the output directory
    let output_dir = if target_folder.is_empty()
        || target_folder == "~mods"
        || target_folder == root_folder_name
    {
        mod_directory.clone()
    } else {
        mod_directory.join(&target_folder)
    };

    // Create output directory if it doesn't exist (for "New Folder" drops and subfolder preservation)
    if !output_dir.exists() {
        std::fs::create_dir_all(&output_dir)
            .map_err(|e| format!("Failed to create target folder '{}': {}", target_folder, e))?;
        info!(
            "[QuickOrganize] Created target folder: {}",
            output_dir.display()
        );
    }

    let location_label = if target_folder.is_empty()
        || target_folder == "~mods"
        || target_folder == root_folder_name
    {
        format!("{} (root)", root_folder_name)
    } else {
        target_folder.clone()
    };

    let dropped = paths.clone();
    let r = quick_organize_impl(paths, output_dir, location_label, selections, renames, flatten, drop_id.as_deref(), &|m| { let _ = window.emit("install_log", m); });
    if let Ok(files) = &r {
        xtra_activity::record("install", &dropped, &[], ""); // repakxtra: What changed? (a drop on a Library folder)
        xtra_vfx_names::note_installed(files);
    }
    r
    }).await
}

/// Locks the destination to wherever `existing_mod_path` currently lives instead of a
/// folder the user picks. Used when a dropped archive/pak is recognized as an update to a
/// mod Repak-X already knows the location of (e.g. Project Galacta), including when that
/// mod lives outside `~mods` entirely (the base game's `Paks` folder) - `quick_organize`
/// can't reach that, since its output directory is always relative to `state.game_path`.
///
/// `new_base_name` is the exact stem (no extension) the caller wants the replacement to
/// land as - normally the existing mod's own stem, so the file this replaces disappears
/// via `quick_organize_impl`'s own clean-base-name cleanup regardless of what name the new
/// archive happens to ship internally. Since that shared copy step has no notion of "the
/// mod that used to be here", it always writes the result enabled; if the existing mod was
/// disabled, this restores that state afterward (mirrors `update_mod`'s equivalent step).
#[tauri::command]
async fn quick_organize_locked(
    paths: Vec<String>,
    existing_mod_path: String,
    new_base_name: String,
    selections: Option<Vec<String>>,
    renames: Option<std::collections::HashMap<String, String>>,
    flatten: Option<bool>,
    window: Window,
) -> Result<i32, String> {
    renames.iter().flat_map(|r| r.values()).chain([&new_base_name]).try_for_each(|n| crate::xtra_bundle::typed_name(n))?;
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    crate::blocking(move || {
    let existing = PathBuf::from(&existing_mod_path);
    let output_dir = existing
        .parent()
        .ok_or_else(|| "Existing mod path has no parent directory".to_string())?
        .to_path_buf();

    let disabled_ext = match existing.extension().and_then(|s| s.to_str()) {
        Some("bak_repak") => Some("bak_repak"),
        Some("pak_disabled") => Some("pak_disabled"),
        _ => None,
    };

    let location_label = format!("Project Galacta's current location ({})", output_dir.display());
    let dropped = paths.clone();
    let count = quick_organize_impl(
        paths,
        output_dir.clone(),
        location_label,
        selections,
        renames,
        flatten,
        None,
        &|m| { let _ = window.emit("install_log", m); },
    )?.len() as i32;
    if count > 0 { xtra_activity::record("install", &dropped, &[], ""); } // repakxtra: What changed?

    // The shared copy step above always installs enabled; restore the disabled state the
    // replaced mod had, since nothing else here has a reason to flip it back off.
    if let Some(ext) = disabled_ext {
        let new_pak = output_dir.join(format!("{}.pak", new_base_name));
        if new_pak.exists() {
            let disabled_path = crate::xtra_bundle::companion(&new_pak, ext); // repakxtra
            // repakxtra: the lock, right before this rename too
            if let Err(e) = crate::xtra_lock::change_io(&[&new_pak]).and_then(|()| std::fs::rename(&new_pak, &disabled_path)) {
                return Err(format!("It was updated, but it could not be turned off again as it was before: {}", crate::xtra_lock::plain(e.to_string()))); // repakxtra
            }
        }
    }

    Ok(count)
    }).await
}

/// Shared implementation behind `quick_organize` and `quick_organize_locked`: copies (and
/// extracts, if archives) the given paths into `output_dir`, replacing any existing mod
/// there whose clean base name matches first. `location_label` is only used for the
/// `install_log` messages. Returns the files it put in, never none.
fn quick_organize_impl(
    paths: Vec<String>,
    output_dir: PathBuf,
    location_label: String,
    selections: Option<Vec<String>>,
    renames: Option<std::collections::HashMap<String, String>>,
    flatten: Option<bool>,
    drop_id: Option<&str>,
    log: &dyn Fn(String),
) -> Result<Vec<PathBuf>, String> {
    use crate::install_mod::install_mod_logic::archives::{extract_7z, extract_rar, extract_zip};
    use walkdir::WalkDir;

    // Resolve the optional install options into their defaults.
    let flatten = flatten.unwrap_or(false);
    // repakxtra: keys compare without case (the overlay lists A.PAK, the walk below anchors on A.pak)
    let selections: Option<std::collections::HashSet<String>> =
        selections.map(|v| v.into_iter().map(|k| k.to_lowercase()).collect());
    let renames: std::collections::HashMap<String, String> =
        renames.unwrap_or_default().into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
    let seen = std::cell::RefCell::new(std::collections::HashSet::<String>::new());

    // The key for an entry (its path inside the archive or folder): a
    // bundle is identified by its .pak when it has one, otherwise its .utoc, so
    // the .pak and .utoc branches below agree on a single key per bundle.
    let entry_key = |entry_path: &Path, base_path: &Path| -> String {
        let pak = entry_path.with_extension("pak");
        let anchor = if pak.exists() {
            pak
        } else {
            entry_path.to_path_buf()
        };
        anchor
            .strip_prefix(base_path)
            .unwrap_or(&anchor)
            .to_string_lossy()
            .replace('\\', "/")
    };

    let is_selected = |key: &str| -> bool {
        let key = key.to_lowercase();
        let picked = match &selections {
            // None means "no selection was made", i.e. install everything
            None => true,
            Some(set) => set.contains(&key),
        };
        if picked {
            seen.borrow_mut().insert(key);
        }
        picked
    };

    // repakxtra: everything is built in a private folder beside the mods (same drive) and swapped in only when every
    // selected file is there, with the replaced copy going to Recently deleted in that same step (as install_mods does)
    let real_dir = output_dir;
    let stage = crate::xtra_bundle::staging_dir(&real_dir, "installing")?;
    struct RemoveStage(PathBuf);
    impl Drop for RemoveStage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _remove_stage = RemoveStage(stage.clone());
    let output_dir = stage.clone();
    let mut failures: Vec<String> = Vec::new();
    let mut retire: Vec<PathBuf> = Vec::new();
    let mut written: std::collections::HashMap<PathBuf, PathBuf> = std::collections::HashMap::new();
    let mut cleaned_bases = std::collections::HashSet::new();
    let mut unread: Vec<String> = Vec::new();

    // the installed files this one replaces (same clean base name in the folder it lands in): noted, moved at the swap
    let mut cleanup_conflicting_mods = |dest_dir: &Path, incoming_filename: &str| {
        let clean_base = get_clean_base_name(incoming_filename);
        if clean_base.is_empty() {
            return;
        }
        let real = real_dir.join(dest_dir.strip_prefix(&stage).unwrap_or(Path::new("")));
        if !cleaned_bases.insert((real.clone(), clean_base.clone())) {
            return;
        }
        if !real.exists() {
            return;
        }
        let listed = std::fs::read_dir(&real).and_then(|d| d.collect::<Result<Vec<_>, _>>());
        for entry in listed.unwrap_or_else(|e| { unread.push(format!("Could not read {}: {}", real.display(), e)); Vec::new() }) {
            let entry_path = entry.path();
            if entry_path.is_file()
                && entry_path.file_name().and_then(|n| n.to_str()).is_some_and(|n| get_clean_base_name(n) == clean_base)
            {
                retire.push(entry_path);
            }
        }
    };

    info!(
        "[QuickOrganize] Copying {} file(s) to '{}'",
        paths.len(),
        output_dir.display()
    );
    log(format!("[QuickOrganize] Copying to folder: {}", location_label));

    /// Helper to compute relative path from a base directory to preserve subfolder structure
    fn get_relative_subpath(entry_path: &Path, base_path: &Path) -> Option<PathBuf> {
        entry_path
            .parent()
            .and_then(|parent| parent.strip_prefix(base_path).ok())
            .map(|rel| rel.to_path_buf())
            .filter(|rel| !rel.as_os_str().is_empty())
    }

    /// repakxtra: true when another source bundle already lands under this name (two flattened or loose files called
    /// Foo.pak would silently replace each other). A bundle's own .pak, .utoc, and .ucas share one key.
    fn clash(written: &mut std::collections::HashMap<PathBuf, PathBuf>, dest_dir: &Path, name: &str, src: &Path) -> bool {
        let key = |dir: &Path, n: &str| dir.join(crate::xtra_bundle::stem(n).to_lowercase());
        let from = key(src.parent().unwrap_or(Path::new("")), &src.file_name().unwrap_or_default().to_string_lossy());
        written.insert(key(dest_dir, name), from.clone()).is_some_and(|prev| prev != from)
    }

    /// Helper to get the destination directory for IoStore bundles with subfolder preservation
    fn get_iostore_dest_dir(
        entry_path: &Path,
        base_path: &Path,
        output_dir: &Path,
        log: &dyn Fn(String),
    ) -> Result<PathBuf, String> {
        if let Some(rel_subpath) = get_relative_subpath(entry_path, base_path) {
            let dest_subdir = output_dir.join(&rel_subpath);
            if !dest_subdir.exists() {
                std::fs::create_dir_all(&dest_subdir).map_err(|e| {
                    format!(
                        "Failed to create subfolder '{}': {}",
                        rel_subpath.display(),
                        e
                    )
                })?;
                info!(
                    "[QuickOrganize] Created subfolder: {}",
                    rel_subpath.display()
                );
                log(format!(
                        "[QuickOrganize] Created subfolder: {}",
                        rel_subpath.display()
                    ));
            }
            Ok(dest_subdir)
        } else {
            Ok(output_dir.to_path_buf())
        }
    }

    for path_str in paths {
        let path = PathBuf::from(&path_str);

        if !path.exists() {
            warn!("[QuickOrganize] Path does not exist: {}", path_str);
            failures.push(format!("{} is missing", path_str));
            continue;
        }

        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase(); // repakxtra: Mod.ZIP too

        // Handle archives - extract and copy contents preserving subfolder structure
        if ext == "zip" || ext == "rar" || ext == "7z" {
            log(format!(
                    "[QuickOrganize] Extracting archive: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));

            // repakxtra: the drop's check for loose assets unpacked it already
            let kept = drop_id.and_then(|d| crate::xtra_unpacked::dir_of(&path, d));
            let temp_dir =
                tempfile::tempdir().map_err(|e| format!("Failed to create temp dir: {}", e))?;
            let temp_path = kept.as_deref().unwrap_or(temp_dir.path());
            let temp_path_str = temp_path.to_str().unwrap();

            // Extract archive
            let extract_result = if kept.is_some() {
                Ok(())
            } else if ext == "zip" {
                extract_zip(path.to_str().unwrap(), temp_path_str)
            } else if ext == "rar" {
                extract_rar(path.to_str().unwrap(), temp_path_str)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
            } else {
                extract_7z(path.to_str().unwrap(), temp_path_str)
            };

            if let Err(e) = extract_result {
                let msg = crate::install_mod::install_mod_logic::archives::describe_extract_error(&path, &e.to_string());
                error!("[QuickOrganize] {}", msg);
                log(format!("[QuickOrganize] ERROR: {}", msg));
                failures.push(msg);
                continue;
            }

            // Find and copy all pak/utoc/ucas files from extracted content with subfolder preservation
            let mut processed_utocs: std::collections::HashSet<PathBuf> =
                std::collections::HashSet::new();

            for entry in WalkDir::new(temp_path).into_iter() {
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => { failures.push(format!("Could not read {}", e)); continue; } // repakxtra: an unreadable folder is not a smaller mod
                };
                let entry_path = entry.path();
                if crate::xtra_setup::is_managed_loader(entry_path) { continue; } // repakxtra: an archive's mod loader is Setup's
                if let Some(entry_ext) = entry_path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()) {
                    if entry_ext == "pak" {
                        let key = entry_key(entry_path, temp_path);
                        if !is_selected(&key) {
                            continue;
                        }
                        if let Some(e) = missing_part(entry_path) { failures.push(e); continue; }

                        // Flatten drops the archive's internal folders
                        let dest_dir = if flatten {
                            output_dir.clone()
                        } else {
                            match get_iostore_dest_dir(
                                entry_path,
                                temp_path,
                                &output_dir,
                                log,
                            ) {
                                Ok(d) => d,
                                Err(e) => {
                                    error!("[QuickOrganize] {}", e);
                                    log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                    continue;
                                }
                            }
                        };

                        let file_name_str = match renames.get(&key.to_lowercase()) {
                            Some(stem) => format!("{}.pak", stem),
                            None => entry_path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                        };
                        let dest = dest_dir.join(&file_name_str);

                        cleanup_conflicting_mods(&dest_dir, &file_name_str);

                        // repakxtra: two different files flattened to one name would silently replace each other
                        if clash(&mut written, &dest_dir, &file_name_str, entry_path) {
                            failures.push(format!("Two files would both land as {}", file_name_str));
                            continue;
                        }
                        if let Err(e) = std::fs::copy(entry_path, &dest) {
                            error!(
                                "[QuickOrganize] Failed to copy {}: {}",
                                entry_path.file_name().unwrap().to_string_lossy(),
                                e
                            );
                            failures.push(format!("Could not copy {}: {}", file_name_str, e));
                        } else {
                            let rel_dest = dest.strip_prefix(&output_dir).unwrap_or(&dest);
                            info!("[QuickOrganize] Copied: {}", rel_dest.display());
                            log(format!("[QuickOrganize] Copied: {}", rel_dest.display()));
                        }
                    } else if entry_ext == "utoc" {
                        // Process IoStore with compression check, preserving subfolder structure
                        let ucas_path = entry_path.with_extension("ucas");
                        if ucas_path.exists() && !processed_utocs.contains(entry_path) {
                            processed_utocs.insert(entry_path.to_path_buf());

                            let key = entry_key(entry_path, temp_path);
                            if !is_selected(&key) {
                                continue;
                            }
                            if let Some(e) = missing_part(entry_path) { failures.push(e); continue; }
                            let rename = renames.get(&key.to_lowercase()).map(|s| s.as_str());

                            // Flatten drops the archive's internal folders
                            let dest_dir = if flatten {
                                output_dir.clone()
                            } else {
                                match get_iostore_dest_dir(
                                    entry_path,
                                    temp_path,
                                    &output_dir,
                                    log,
                                ) {
                                    Ok(d) => d,
                                    Err(e) => {
                                        error!("[QuickOrganize] {}", e);
                                        log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                        continue;
                                    }
                                }
                            };

                            let file_name_str = match rename {
                                Some(stem) => format!("{}.utoc", stem),
                                None => entry_path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string(),
                            };
                            cleanup_conflicting_mods(&dest_dir, &file_name_str);
                            if clash(&mut written, &dest_dir, &file_name_str, entry_path) {
                                failures.push(format!("Two files would both land as {}", file_name_str));
                                continue;
                            }

                            match copy_iostore_with_compression_check(
                                entry_path, &dest_dir, log, rename,
                            ) {
                                Ok(_) => {}
                                Err(e) => {
                                    error!("[QuickOrganize] Failed to process IoStore: {}", e);
                                    log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                }
                            }
                        }
                    }
                    // Skip .ucas files - they're handled together with .utoc
                }
            }
        }
        // Handle pak files (and their iostore companions) - no subfolder structure for single files
        else if ext == "pak" {
            if let Some(e) = missing_part(&path) { failures.push(e); continue; }
            // A loose file is keyed by its own name, and has no structure to flatten
            let orig_name = path.file_name().unwrap().to_string_lossy().to_string();
            seen.borrow_mut().insert(orig_name.to_lowercase());
            let rename = renames.get(&orig_name.to_lowercase()).map(|s| s.as_str());

            let file_name_str = match rename {
                Some(stem) => format!("{}.pak", stem),
                None => orig_name.clone(),
            };
            let dest = output_dir.join(&file_name_str);

            cleanup_conflicting_mods(&output_dir, &file_name_str);
            if clash(&mut written, &output_dir, &file_name_str, &path) {
                failures.push(format!("Two files would both land as {}", file_name_str));
                continue;
            }

            // Copy the pak file
            if let Err(e) = std::fs::copy(&path, &dest) {
                error!("[QuickOrganize] Failed to copy {}: {}", file_name_str, e);
                failures.push(format!("Could not copy {}: {}", file_name_str, e));
                continue;
            }

            info!("[QuickOrganize] Copied: {}", file_name_str);
            log(format!("[QuickOrganize] Copied: {}", file_name_str));

            // Also handle utoc and ucas if they exist (IoStore package)
            let utoc_path = path.with_extension("utoc");
            let ucas_path = path.with_extension("ucas");

            if utoc_path.exists() && ucas_path.exists() {
                match copy_iostore_with_compression_check(&utoc_path, &output_dir, log, rename)
                {
                    Ok(_) => {}
                    Err(e) => {
                        error!("[QuickOrganize] Failed to process IoStore: {}", e);
                        log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                    }
                }
            }
        }
        // Handle utoc files directly (IoStore bundle without .pak or with .bak_repak)
        else if ext == "utoc" {
            let ucas_path = path.with_extension("ucas");
            if ucas_path.exists() {
                if let Some(e) = missing_part(&path) { failures.push(e); continue; }
                let orig_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                seen.borrow_mut().insert(orig_name.to_lowercase());
                let rename = renames.get(&orig_name.to_lowercase()).map(|s| s.as_str());
                let file_name_str = match rename {
                    Some(stem) => format!("{}.utoc", stem),
                    None => orig_name.clone(),
                };
                cleanup_conflicting_mods(&output_dir, &file_name_str);
                if clash(&mut written, &output_dir, &file_name_str, &path) {
                    failures.push(format!("Two files would both land as {}", file_name_str));
                    continue;
                }

                match copy_iostore_with_compression_check(&path, &output_dir, log, rename) {
                    Ok(_) => {}
                    Err(e) => {
                        error!("[QuickOrganize] Failed to process IoStore: {}", e);
                        log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                    }
                }
            }
        }
        // Handle directories - copy all pak/utoc/ucas files preserving subfolder structure
        else if path.is_dir() {
            let mut processed_utocs: std::collections::HashSet<PathBuf> =
                std::collections::HashSet::new();

            for entry in WalkDir::new(&path).into_iter().filter_entry(crate::xtra_bundle::not_staging) {
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => { failures.push(format!("Could not read {}", e)); continue; } // repakxtra: an unreadable folder is not a smaller mod
                };
                let entry_path = entry.path();
                if let Some(entry_ext) = entry_path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()) {
                    if entry_ext == "pak" {
                        let key = entry_key(entry_path, &path);
                        if !is_selected(&key) {
                            continue;
                        }
                        if let Some(e) = missing_part(entry_path) { failures.push(e); continue; }

                        // Flatten drops the source folder's internal structure
                        let dest_dir = if flatten {
                            output_dir.clone()
                        } else {
                            match get_iostore_dest_dir(entry_path, &path, &output_dir, log) {
                                Ok(d) => d,
                                Err(e) => {
                                    error!("[QuickOrganize] {}", e);
                                    log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                    continue;
                                }
                            }
                        };

                        let file_name_str = match renames.get(&key.to_lowercase()) {
                            Some(stem) => format!("{}.pak", stem),
                            None => entry_path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                        };
                        let dest = dest_dir.join(&file_name_str);

                        cleanup_conflicting_mods(&dest_dir, &file_name_str);

                        // repakxtra: two different files flattened to one name would silently replace each other
                        if clash(&mut written, &dest_dir, &file_name_str, entry_path) {
                            failures.push(format!("Two files would both land as {}", file_name_str));
                            continue;
                        }
                        if let Err(e) = std::fs::copy(entry_path, &dest) {
                            error!(
                                "[QuickOrganize] Failed to copy {}: {}",
                                entry_path.file_name().unwrap().to_string_lossy(),
                                e
                            );
                            failures.push(format!("Could not copy {}: {}", file_name_str, e));
                        } else {
                            let rel_dest = dest.strip_prefix(&output_dir).unwrap_or(&dest);
                            info!("[QuickOrganize] Copied: {}", rel_dest.display());
                            log(format!("[QuickOrganize] Copied: {}", rel_dest.display()));
                        }
                    } else if entry_ext == "utoc" {
                        // Process IoStore with compression check, preserving subfolder structure
                        let ucas_path = entry_path.with_extension("ucas");
                        if ucas_path.exists() && !processed_utocs.contains(entry_path) {
                            processed_utocs.insert(entry_path.to_path_buf());

                            let key = entry_key(entry_path, &path);
                            if !is_selected(&key) {
                                continue;
                            }
                            if let Some(e) = missing_part(entry_path) { failures.push(e); continue; }
                            let rename = renames.get(&key.to_lowercase()).map(|s| s.as_str());

                            // Flatten drops the source folder's internal structure
                            let dest_dir = if flatten {
                                output_dir.clone()
                            } else {
                                match get_iostore_dest_dir(entry_path, &path, &output_dir, log)
                                {
                                    Ok(d) => d,
                                    Err(e) => {
                                        error!("[QuickOrganize] {}", e);
                                        log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                        continue;
                                    }
                                }
                            };

                            let file_name_str = match rename {
                                Some(stem) => format!("{}.utoc", stem),
                                None => entry_path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string(),
                            };
                            cleanup_conflicting_mods(&dest_dir, &file_name_str);
                            if clash(&mut written, &dest_dir, &file_name_str, entry_path) {
                                failures.push(format!("Two files would both land as {}", file_name_str));
                                continue;
                            }

                            match copy_iostore_with_compression_check(
                                entry_path, &dest_dir, log, rename,
                            ) {
                                Ok(_) => {}
                                Err(e) => {
                                    error!("[QuickOrganize] Failed to process IoStore: {}", e);
                                    log(format!("[QuickOrganize] ERROR: {}", e)); failures.push(e.to_string());
                                }
                            }
                        }
                    }
                    // Skip .ucas files - they're handled together with .utoc
                }
            }
        }
    }

    failures.append(&mut unread);
    // a picked entry that never came up would otherwise just be missing from a "successful" install
    if let Some(set) = &selections {
        let seen = seen.borrow();
        failures.extend(set.iter().filter(|k| !seen.contains(*k)).map(|k| format!("{} was not found in it", k)));
    }
    if !failures.is_empty() {
        return Err(format!(
            "Nothing was installed and the mods folder is unchanged. {}{}",
            failures[0],
            if failures.len() > 1 { format!(" (and {} more problems)", failures.len() - 1) } else { String::new() }
        ));
    }
    let staged = WalkDir::new(&stage).into_iter().collect::<Result<Vec<_>, _>>().map_err(|e| format!("Nothing was installed and the mods folder is unchanged. Could not read {e}"))?;
    for toc in staged.iter().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc"))) {
        std::fs::read(toc).map_err(|e| e.to_string()).and_then(|bytes| crate::xtra_container::check_payload(toc, &bytes)).map_err(|e| {
            warn!("[QuickOrganize] {}: {}", toc.display(), e);
            format!("Nothing was installed and the mods folder is unchanged. {} is damaged or not all there", toc.file_name().unwrap_or_default().to_string_lossy())
        })?;
    }
    let moves: Vec<(PathBuf, PathBuf)> = staged
        .into_iter()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let mut to = real_dir.join(e.path().strip_prefix(&stage).unwrap_or(e.path()));
            // Mod.PAK lands as Mod.pak: the Library reads only a lowercase .pak as on
            if let Some(x) = to.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()) {
                to.set_extension(x);
            }
            (e.path().to_path_buf(), to)
        })
        .collect();
    if moves.is_empty() {
        return Err("Nothing in it could be installed: no .pak, or .utoc with its .ucas, was found".to_string());
    }
    for (from, _) in &moves {
        if from.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) {
            std::fs::read(from).map_err(|e| e.to_string())
                .and_then(|toc| crate::xtra_container::check_payload(from, &toc))
                .map_err(|e| format!("Nothing was installed and the mods folder is unchanged. {e}"))?;
        }
    }
    // every file that moves out must be free first, so the game holding one .ucas never leaves a mixed mod
    let mut in_place: Vec<PathBuf> = moves.iter().map(|(_, to)| to.clone()).collect();
    in_place.extend(retire.iter().cloned());
    crate::xtra_lock::moves(&moves, &retire)?; // repakxtra: in words that say which mod the game has
    xtra_ops::all_free(&in_place)?;
    for (_, to) in &moves {
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {}", dir.display(), e))?;
        }
    }
    crate::xtra_bundle::replace_all_retiring(&moves, &retire)?;

    log(format!("[QuickOrganize] Done! Copied {} file(s)", moves.len()));
    info!("[QuickOrganize] Completed: {} files copied to {}", moves.len(), real_dir.display());
    Ok(moves.into_iter().map(|(_, to)| to).collect())
}

#[cfg(test)]
mod quick_organize_tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    struct Lib {
        _d: tempfile::TempDir,
        mods: PathBuf,
        src: PathBuf,
    }

    fn lib() -> Lib {
        let d = tempfile::tempdir().unwrap();
        let (mods, src) = (d.path().join("mods"), d.path().join("src"));
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(&src).unwrap();
        for e in ["pak", "utoc", "ucas"] {
            fs::write(mods.join(format!("Foo_9999999_P.{e}")), format!("old {e}")).unwrap();
        }
        // the new copy is a plain .pak: an IoStore source would ask the .NET asset tool, which CI does not build
        fs::write(src.join("Foo_9999999_P.pak"), "new pak").unwrap();
        Lib { _d: d, mods, src }
    }

    fn run(paths: &[PathBuf], to: &Path) -> Result<i32, String> {
        let paths = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        super::quick_organize_impl(paths, to.to_path_buf(), String::new(), None, None, None, None, &|_| {}).map(|put| put.len() as i32)
    }

    fn files(dir: &Path) -> Vec<(String, String)> {
        let mut v: Vec<_> = fs::read_dir(dir).unwrap().flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), fs::read_to_string(e.path()).unwrap_or_else(|_| "<dir>".into())))
            .collect();
        v.sort();
        v
    }

    /// The replaced copy went to the real Recently deleted: remove that entry so tests leave nothing in the app's list.
    fn forget_trash(under: &Path) {
        let under = under.to_string_lossy().to_lowercase();
        for entry in fs::read_dir(crate::xtra_trash::trash_dir()).into_iter().flatten().flatten() {
            let ours = fs::read_dir(entry.path()).into_iter().flatten().flatten().any(|f| {
                f.path().extension().is_some_and(|x| x == "from")
                    && fs::read_to_string(f.path()).is_ok_and(|s| s.to_lowercase().starts_with(&under))
            });
            if ours {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    #[test]
    fn a_replace_lands_every_file_and_retires_the_old_copy() {
        let l = lib();
        fs::write(l.mods.join("Foo_9999999_P.bak_repak"), "old off").unwrap();
        let r = run(&[l.src.join("Foo_9999999_P.pak")], &l.mods);
        forget_trash(&l.mods);
        assert_eq!(r, Ok(1));
        assert_eq!(files(&l.mods), [("Foo_9999999_P.pak".to_string(), "new pak".to_string())], "new copy only, no staging folder, the old set and its off copy gone");
        assert_eq!(files(&l.src).len(), 1, "the source is never touched");
    }

    #[test]
    fn a_number_without_the_patch_marker_is_another_mod() {
        let l = lib();
        for stem in ["Voice_14999999", "Voice_99", "Voice_9_P", "Voice_15999999_P"] {
            for e in ["pak", "utoc", "ucas"] {
                fs::write(l.mods.join(format!("{stem}.{e}")), stem).unwrap();
            }
        }
        fs::write(l.src.join("Voice_9999999_P.pak"), "new").unwrap();
        let r = run(&[l.src.join("Voice_9999999_P.pak")], &l.mods);
        forget_trash(&l.mods);
        assert_eq!(r, Ok(1));
        let mut left: Vec<_> = files(&l.mods).into_iter().map(|(n, _)| n).filter(|n| n.starts_with("Voice")).collect();
        left.sort();
        let mut kept: Vec<_> = ["Voice_14999999", "Voice_99", "Voice_9_P"].iter().flat_map(|s| ["pak", "ucas", "utoc"].map(|e| format!("{s}.{e}"))).collect();
        kept.push("Voice_9999999_P.pak".into());
        kept.sort();
        assert_eq!(left, kept, "the three other mods are whole, only the mod's own old priority is replaced");
    }

    #[test]
    fn an_old_tag_key_drops_a_number_only_with_the_patch_marker() {
        let key = |n: &str| crate::get_mod_key(Path::new(n));
        assert_eq!(key("Voice_14999999.pak"), "Voice_14999999");
        assert_eq!(["Voice_14999999_P.pak", "Voice_9999999.pak"].map(key), ["Voice"; 2], "nines came off with or without it when the keys were saved");
    }

    #[cfg(windows)]
    #[test]
    fn a_held_ucas_installs_nothing_and_keeps_the_old_mod() {
        use std::os::windows::fs::OpenOptionsExt;
        let l = lib();
        let before = files(&l.mods);
        // the game holds its paks open with no sharing
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(l.mods.join("Foo_9999999_P.ucas")).unwrap();
        let r = run(&[l.src.join("Foo_9999999_P.pak")], &l.mods);
        drop(held);
        forget_trash(&l.mods);
        assert!(r.is_err());
        assert_eq!(files(&l.mods), before, "old files intact, nothing new, no staging folder");
    }

    #[test]
    fn one_failing_entry_installs_none_of_them() {
        let l = lib();
        fs::write(l.src.join("Bar_9999999_P.pak"), "bar").unwrap();
        let before = files(&l.mods);
        let r = run(&[l.src.join("Bar_9999999_P.pak"), l.src.join("Gone_9999999_P.pak")], &l.mods);
        assert!(r.is_err());
        assert_eq!(files(&l.mods), before);
    }

    #[test]
    fn nothing_installable_is_an_error_and_an_uppercase_extension_installs() {
        let l = lib();
        fs::write(l.src.join("notes.txt"), "x").unwrap();
        let before = files(&l.mods);
        assert!(run(&[l.src.join("notes.txt")], &l.mods).is_err());
        assert_eq!(files(&l.mods), before);

        fs::write(l.src.join("Up_9999999_P.PAK"), "up").unwrap();
        assert_eq!(run(&[l.src.join("Up_9999999_P.PAK")], &l.mods), Ok(1));
        assert!(files(&l.mods).contains(&("Up_9999999_P.pak".to_string(), "up".to_string())));
    }

    #[test]
    fn picked_entries_match_without_case_and_a_missing_pick_installs_nothing() {
        let l = lib();
        let zip_path = l.src.join("Pack.ZIP");
        let mut z = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        for (name, body) in [("A_9999999_P.PAK", "a"), ("B_9999999_P.pak", "b")] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let go = |picks: &[&str]| {
            let picks = Some(picks.iter().map(|s| s.to_string()).collect());
            super::quick_organize_impl(vec![zip_path.to_string_lossy().into_owned()], l.mods.clone(), String::new(), picks, None, None, None, &|_| {})
        };
        let before = files(&l.mods);
        assert!(go(&["A_9999999_P.PAK", "Gone_9999999_P.pak"]).is_err());
        assert_eq!(files(&l.mods), before);
        let mut put = go(&["A_9999999_P.PAK", "B_9999999_P.pak"]).unwrap();
        put.sort();
        assert_eq!(put, ["A_9999999_P.pak", "B_9999999_P.pak"].map(|n| l.mods.join(n)), "its own files alone, and none of the mod that was there");
        let landed = files(&l.mods);
        assert!(landed.contains(&("A_9999999_P.pak".into(), "a".into())) && landed.contains(&("B_9999999_P.pak".into(), "b".into())));
    }

    #[test]
    fn a_drops_unpacked_archive_is_installed_until_the_archive_changes() {
        let l = lib();
        let zip_path = l.src.join("Drop.zip");
        let zipped = |body: &str| {
            let mut z = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
            z.start_file("in/D_9999999_P.pak", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, body.as_bytes()).unwrap();
            z.finish().unwrap();
        };
        zipped("one");
        let at = fs::metadata(&zip_path).unwrap().modified().unwrap();
        let unpacked = crate::xtra_unpacked::unpack_for_drop(&zip_path, "a drop").unwrap();
        let kept = unpacked.dir.clone();
        drop(unpacked);
        fs::write(kept.join("in/D_9999999_P.pak"), "kept").unwrap(); // tells the drop's folder from a fresh unpack
        let go = |drop: Option<&str>| {
            let to = tempfile::tempdir().unwrap(); // nothing to replace, so nothing goes to the real Recently deleted
            super::quick_organize_impl(vec![zip_path.to_string_lossy().into_owned()], to.path().into(), String::new(), None, None, None, drop, &|_| {}).unwrap();
            fs::read_to_string(to.path().join("in/D_9999999_P.pak")).unwrap()
        };
        assert_eq!(go(Some("a drop")), "kept", "not unpacked again");
        assert_eq!([go(Some("another drop")), go(None)], ["one", "one"], "never another drop's folder");
        zipped("two");
        fs::File::options().write(true).open(&zip_path).unwrap().set_modified(at).unwrap();
        assert_eq!(go(Some("a drop")), "two", "a changed archive is unpacked again, also at the same size and time");
        crate::xtra_unpacked::forget_unpacked_archives(Some("another drop".into()));
        assert!(kept.is_dir(), "one drop never deletes another's");
        crate::xtra_unpacked::forget_unpacked_archives(Some("a drop".into()));
        assert!(!kept.exists());
    }

    #[test]
    fn a_container_brings_the_main_file_of_a_mod_that_is_off() {
        for ending in ["bak_repak", "pak.bak_repak", "pak_disabled"] {
            let d = tempfile::tempdir().unwrap();
            let (toc, main) = (d.path().join("Foo.v2_9999999_P.utoc"), d.path().join(format!("Foo.v2_9999999_P.{ending}")));
            fs::write(&toc, "t").unwrap();
            assert_eq!(super::off_main(&toc), None);
            fs::write(&main, "p").unwrap();
            assert_eq!(super::off_main(&toc), Some(main), "{ending}");
        }
    }

    #[test]
    fn half_a_mod_never_takes_the_place_of_a_whole_one() {
        for bytes in [crate::xtra_container_write::empty_pak(&crate::xtra_iostore_read::aes_key()), Vec::new()] {
            let l = lib();
            let empty = l.src.join("Foo_9999999_P.pak");
            fs::write(&empty, bytes).unwrap();
            let before = files(&l.mods);
            let r = run(&[empty], &l.mods);
            forget_trash(&l.mods);
            assert!(r.is_err());
            assert_eq!(files(&l.mods), before);
        }
        let zip_of = |to: &Path, names: &[String]| {
            let mut z = zip::ZipWriter::new(fs::File::create(to).unwrap());
            for n in names {
                z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut z, b"new").unwrap();
            }
            z.finish().unwrap();
        };
        for parts in [["pak", "utoc"].as_slice(), &["pak", "ucas"], &["utoc", "ucas"]] {
            for how in ["zip", "folder", "loose"] {
                let l = lib();
                fs::remove_file(l.src.join("Foo_9999999_P.pak")).unwrap();
                let names: Vec<String> = parts.iter().map(|x| format!("Foo_9999999_P.{x}")).collect();
                let from = if how == "zip" {
                    zip_of(&l.src.join("a.zip"), &names);
                    l.src.join("a.zip")
                } else {
                    names.iter().for_each(|n| fs::write(l.src.join(n), "new").unwrap());
                    if how == "folder" { l.src.clone() } else { l.src.join(&names[0]) }
                };
                let before = files(&l.mods);
                let r = run(&[from], &l.mods);
                forget_trash(&l.mods);
                assert!(r.is_err(), "{parts:?} {how}");
                assert_eq!(files(&l.mods), before, "{parts:?} {how}");
            }
        }
        // a .pak that is empty or only names a container's chunks is the rest of a mod whose .utoc and .ucas are missing
        for (what, bytes) in [("names chunks", crate::xtra_pak_index::tests::pak(&[("/", "chunknames", 4)], false)), ("empty", crate::xtra_container_write::empty_pak(&crate::xtra_iostore_read::aes_key()))] {
            let l = lib();
            let stub = l.src.join("Foo_9999999_P.pak");
            fs::write(&stub, bytes).unwrap();
            let before = files(&l.mods);
            let r = run(&[stub], &l.mods);
            forget_trash(&l.mods);
            assert!(r.is_err(), "{what}");
            assert_eq!(files(&l.mods), before, "{what}");
        }
    }

    #[test]
    fn a_container_that_would_land_incomplete_never_takes_the_place_of_a_whole_one() {
        let go = |partitions: u32, change: &dyn Fn(&Path)| {
            let l = lib();
            let made = tempfile::tempdir().unwrap();
            let (_, toc) = crate::xtra_container::tests::make(made.path(), 2, partitions, |_| true);
            let pak = l.src.join("Foo_9999999_P.pak");
            for ext in ["utoc", "ucas"] {
                fs::copy(toc.with_extension(ext), pak.with_extension(ext)).unwrap();
            }
            let mut bytes = fs::read(pak.with_extension("utoc")).unwrap();
            bytes[88..96].copy_from_slice(&(if partitions == 1 { u64::MAX } else { 48 }).to_le_bytes()); // a part holds one 32-byte block and the gap after it
            fs::write(pak.with_extension("utoc"), bytes).unwrap();
            change(&pak);
            let files = || fs::read_dir(&l.mods).unwrap().flatten().map(|e| (e.file_name(), fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
            let before = files();
            let r = run(&[pak], &l.mods);
            forget_trash(&l.mods);
            (r, files() == before)
        };
        assert_eq!(go(1, &|_| {}), (Ok(3), false), "a whole one goes in");
        let part = |pak: &Path| fs::write(pak.with_file_name("Foo_9999999_P_s1.ucas"), "part").unwrap();
        let (r, same) = go(2, &part);
        assert!(r.is_err_and(|e| e.contains("more than one .ucas")) && same, "its second part is beside it");
        let (r, same) = go(2, &|_| {});
        assert!(r.is_err() && same, "its second part is missing");
        let (r, same) = go(1, &|pak| fs::File::options().write(true).open(pak.with_extension("ucas")).unwrap().set_len(8).unwrap());
        assert!(r.is_err() && same, "a cut short .ucas");
    }

    #[test]
    fn a_container_the_app_wrote_lands_only_whole() {
        use crate::xtra_container_write::{chunk_id, write, Chunk};
        for case in ["whole", "cut", "split"] {
            let l = lib();
            let pak = l.src.join("Foo_9999999_P.pak");
            let chunk = Chunk { id: chunk_id(1, 5), path: Some("A/file.bin".into()), data: vec![7; 128], store: None };
            write(&pak.with_extension("utoc"), &[chunk], &|_| Some(vec![7; 4])).unwrap();
            if case == "cut" { fs::write(pak.with_extension("ucas"), "cut").unwrap(); }
            if case == "split" { fs::write(l.src.join("Foo_9999999_P_s1.ucas"), "more").unwrap(); }
            let before = files(&l.mods);
            let r = run(&[pak], &l.mods);
            forget_trash(&l.mods);
            assert_eq!(r.is_ok(), case == "whole", "{case}: {r:?}");
            if case != "whole" { assert_eq!(files(&l.mods), before); }
        }
    }

    #[test]
    fn a_second_mod_named_s1_is_not_a_split_container() {
        use crate::xtra_container_write::{chunk_id, write, Chunk};
        let l = lib();
        let pair = l.src.join("pair");
        fs::create_dir(&pair).unwrap();
        for name in ["Luna", "Luna_s1"] {
            let pak = pair.join(format!("{name}.pak"));
            fs::write(&pak, name).unwrap();
            let chunk = Chunk { id: chunk_id(1, 5), path: Some("A/file.bin".into()), data: vec![7; 128], store: None };
            write(&pak.with_extension("utoc"), &[chunk], &|_| Some(vec![7; 4])).unwrap();
        }
        assert_eq!(run(&[pair], &l.mods), Ok(6));
    }

    #[test]
    fn flattening_two_files_to_one_name_installs_nothing() {
        let l = lib();
        for sub in ["a", "b"] {
            fs::create_dir_all(l.src.join("pack").join(sub)).unwrap();
            fs::write(l.src.join("pack").join(sub).join("Baz_9999999_P.pak"), sub).unwrap();
        }
        let before = files(&l.mods);
        let paths = vec![l.src.join("pack").to_string_lossy().into_owned()];
        let r = super::quick_organize_impl(paths, l.mods.clone(), String::new(), None, None, Some(true), None, &|_| {});
        assert!(r.is_err());
        assert_eq!(files(&l.mods), before);

        // two loose files with one name, from two folders
        let r = run(&[l.src.join("pack").join("a").join("Baz_9999999_P.pak"), l.src.join("pack").join("b").join("Baz_9999999_P.pak")], &l.mods);
        assert!(r.is_err());
        assert_eq!(files(&l.mods), before);
    }
}

#[tauri::command]
async fn install_mods(
    mods: Vec<ModToInstall>,
    request: Option<String>, // repakxtra: echoed in install_complete, so overlapping installs each hear their own
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    // repakxtra: a refused install lets go of the drop's unpacked archives (xtra_unpacked), the panel is closed by now
    let _mutation = crate::xtra_mutation::edit().inspect_err(|_| xtra_unpacked::forget())?;
    crate::xtra_identity::upstream_guard().inspect_err(|_| xtra_unpacked::forget())?; // repakxtra: not while Repak X is open (both change the same files)
    typed_ok(&mods).inspect_err(|_| xtra_unpacked::forget())?;
    let state = state.inner().clone();
    crate::blocking(move || {
    use std::sync::atomic::{AtomicBool, AtomicI32};
    use std::sync::Arc as StdArc;

    let state_guard = state.lock().unwrap();
    let mod_directory = state_guard.game_path.clone();
    let parallel_processing = state_guard.parallel_processing;
    drop(state_guard);

    if !mod_directory.exists() {
        std::fs::create_dir_all(&mod_directory)
            .map_err(|e| format!("Failed to create mods directory: {}", e))?;
    }

    // The frontend identifies the root folder by its on-disk name (see `get_folders`),
    // so a destination equal to that name means the root itself - joining it onto
    // `mod_directory` would install into a same-named subfolder of the root.
    let root_folder_name = mod_directory
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("~mods")
        .to_string();
    let resolve_subfolder = |subfolder: &str| -> String {
        let trimmed = subfolder.trim_matches(|c| c == '/' || c == '\\');
        if trimmed == "~mods" || trimmed == root_folder_name {
            String::new()
        } else {
            subfolder.to_string()
        }
    };

    // Convert paths to properly initialized InstallableMods
    use crate::install_mod::map_paths_to_mods;

    // Deduplicate paths (multi-PAK archives send the same archive path multiple times)
    let mut by_source = std::collections::HashMap::<&std::path::Path, Vec<usize>>::new();
    let mut unique_paths: Vec<PathBuf> = Vec::new();
    for (index, row) in mods.iter().enumerate() {
        let path = std::path::Path::new(&row.path);
        let rows = by_source.entry(path).or_default();
        if rows.is_empty() { unique_paths.push(path.to_owned()); }
        rows.push(index);
    }

    // Log the paths we're trying to install
    for p in &unique_paths {
        info!("[Install] Processing path: {}", p.display());
        let _ = window.emit(
            "install_log",
            format!("[Install] Processing path: {}", p.display()),
        );
    }

    // repakxtra: one path at a time, so each mod knows the path its install card row carries
    let mut installable_mods: Vec<_> = unique_paths.iter().flat_map(|p| {
        map_paths_to_mods(std::slice::from_ref(p)).into_iter().map(move |m| crate::install_mod::InstallableMod { source: p.clone(), ..m })
    }).collect();
    xtra_unpacked::forget(); // repakxtra: drops of rows that were left out
    changed_archive(&mods)?; // after the unpack, so a change during it counts too
    // repakxtra: a path that gave no mod at all (unreadable or gone since the card opened) is a failed one too, so a
    // partial install never reads as complete
    let mapped: std::collections::HashSet<_> = installable_mods.iter().map(|m| &m.source).collect();
    let unmapped: Vec<serde_json::Value> = unique_paths.iter().filter(|p| !mapped.contains(*p))
        .map(|p| serde_json::json!({ "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "source": p.to_string_lossy(), "whole": true })).collect();
    let unmapped_names: Vec<String> = unmapped.iter().filter_map(|u| u["name"].as_str().map(String::from)).collect();

    // repakxtra: match within each source before applying names or reserving a destination.
    installable_mods.retain_mut(|item| {
        let Some(rows) = by_source.get(item.source.as_path()) else { return false };
        item.request_index = row_of(rows, &mods, &item.mod_name, item.variant.as_deref());
        item.request_index.is_some_and(|i| mods[i].enabled)
    });

    // Check if we actually have mods to install
    if installable_mods.is_empty() {
        if !unmapped_names.is_empty() { xtra_activity::record("install", &[], &unmapped_names, ""); } // repakxtra: What changed? hears it too
        error!(
            "[Install] No valid mods found from {} input path(s)",
            unique_paths.len()
        );
        let _ = window.emit("install_log", "ERROR: No valid mods found to install!");
        let _ = window.emit("install_log", "Possible causes:");
        let _ = window.emit(
            "install_log",
            "  - PAK file couldn't be read (wrong AES key or corrupted)",
        );
        let _ = window.emit(
            "install_log",
            "  - Archive contains no .pak files or content folders",
        );
        let _ = window.emit("install_log", "  - Directory contains no valid content");
        let error_msg = "No valid mods found to install. Check the install logs for details.";
        toast_events::emit_installation_failed(&window, error_msg);
        return Err(format!("Could not install mod: {error_msg}")); // repakxtra: the toast's words, so the two fold into one notice
    }

    for installable in installable_mods.iter_mut() {
        let matched = installable.request_index.and_then(|i| mods.get(i));
        let own_row = matched.filter(|row| installable.source != installable.mod_path && row.mod_name != installable.mod_name);
        if let Some(row) = own_row {
            if let Some(custom) = row.custom_name.as_ref().filter(|c| !c.is_empty()) {
                installable.mod_name = custom.clone();
            }
            installable.install_subfolder = resolve_subfolder(&row.install_subfolder);
            installable.obfuscate = row.obfuscate;
            installable.hybrid = row.hybrid;
            installable.parallel_processing = parallel_processing;
            continue;
        }
        if let Some(mod_to_install) = matched {
            // Apply custom name if provided
            if let Some(ref custom) = mod_to_install.custom_name {
                if !custom.is_empty() {
                    installable.mod_name = custom.clone();
                }
            }

            installable.repak = mod_to_install.to_repak;
            installable.force_legacy_pak = mod_to_install.force_legacy;
            installable.install_subfolder = resolve_subfolder(&mod_to_install.install_subfolder);
            installable.obfuscate = mod_to_install.obfuscate;
            installable.hybrid = mod_to_install.hybrid;
        } else {
            // No matching user settings found (common for archive-expanded mods)
            // IMPORTANT: Do NOT override repak or force_legacy_pak here!
            // These flags were already correctly set by find_mods_from_archive
            // based on the actual PAK contents. Overriding them breaks IoStore conversion.
            if let Some(first_mod) = mods.first() {
                installable.install_subfolder = resolve_subfolder(&first_mod.install_subfolder);
                installable.obfuscate = first_mod.obfuscate;
                installable.hybrid = first_mod.hybrid;
                // repak and force_legacy_pak are intentionally NOT overridden
            }
        }

        installable.parallel_processing = parallel_processing;
    }

    // Use existing installation logic
    let installed_counter = StdArc::new(AtomicI32::new(0));
    let stop_flag = StdArc::new(AtomicBool::new(false));

    let total = installable_mods.len() as i32;
    let counter_clone = installed_counter.clone();
    let _stop_clone = stop_flag.clone();
    let window_clone = window.clone();
    // repakxtra: set once the results are reported, so install_complete never comes before a failure toast. A lock, not
    // a flag: a progress event and the completion never cross (no percent after it is done)
    let reported = StdArc::new(std::sync::Mutex::new(false));
    let reported_by_install = reported.clone();

    // Spawn installation thread
    let window_for_logs = window.clone();
    std::thread::spawn(move || {
        let _mutation = _mutation;
        use std::panic;

        let mut same_count = 0; // repakxtra: mods left out as already installed
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            window_for_logs
                .emit("install_log", "Starting installation...")
                .ok();
            window_for_logs
                .emit(
                    "install_log",
                    format!("Installing {} mod(s)", installable_mods.len()),
                )
                .ok();

            for (idx, imod) in installable_mods.iter().enumerate() {
                window_for_logs
                    .emit(
                        "install_log",
                        format!(
                            "[{}/{}] Mod: {}",
                            idx + 1,
                            installable_mods.len(),
                            imod.mod_name
                        ),
                    )
                    .ok();
                window_for_logs
                    .emit("install_log", format!("  - Repak: {}", imod.repak))
                    .ok();
                window_for_logs
                    .emit(
                        "install_log",
                        format!("  - Force Legacy PAK: {}", imod.force_legacy_pak),
                    )
                    .ok();
            }

            window_for_logs
                .emit("install_log", "Calling installation logic...")
                .ok();
            window_for_logs
                .emit(
                    "install_log",
                    format!("Mod directory: {}", mod_directory.display()),
                )
                .ok();

            use crate::install_mod::install_mod_logic::install_mods_in_viewport;

            window_for_logs
                .emit("install_log", "Entering install_mods_in_viewport...")
                .ok();

            // Log each mod's path before processing
            for (idx, m) in installable_mods.iter().enumerate() {
                window_for_logs
                    .emit(
                        "install_log",
                        format!("  Mod {} path exists: {}", idx, m.mod_path.exists()),
                    )
                    .ok();
                window_for_logs
                    .emit(
                        "install_log",
                        format!("  Mod {} path: {}", idx, m.mod_path.display()),
                    )
                    .ok();
            }

            // repakxtra: an install from the Library never replaces a mod already installed under its name
            installable_mods.iter_mut().for_each(|m| m.keep_both = true);
            let left = xtra_dupes::leave_out_installed(&mod_directory, &mut installable_mods, &window_for_logs); // repakxtra
            same_count = left.same;
            let install_results = install_mods_in_viewport(
                &mut installable_mods,
                &mod_directory,
                &installed_counter,
                &stop_flag,
            );
            xtra_dupes::record_installed(&mod_directory, left, &installable_mods, &install_results); // repakxtra
            window_for_logs
                .emit("install_log", "Exited install_mods_in_viewport")
                .ok();

            // Report per-mod results
            let mut failed: Vec<(String, String)> = Vec::new();
            let mut succeeded: Vec<String> = Vec::new();
            for r in &install_results {
                if r.success {
                    succeeded.push(r.mod_name.clone());
                } else {
                    failed.push((
                        r.mod_name.clone(),
                        r.error
                            .clone()
                            .unwrap_or_else(|| "unknown error".to_string()),
                    ));
                }
            }
            for (name, err) in &failed {
                window_for_logs
                    .emit("install_log", format!("[FAIL] {}: {}", name, err))
                    .ok();
            }
            // repakxtra: What changed?, one line per install, the paths that gave no mod among the failed ones
            xtra_activity::record("install", &succeeded, &failed.iter().map(|f| f.0.clone()).chain(unmapped_names.iter().cloned()).collect::<Vec<_>>(), "");
            window_for_logs
                .emit(
                    "install_log",
                    format!(
                        "Summary: {} succeeded, {} failed",
                        succeeded.len(),
                        failed.len()
                    ),
                )
                .ok();
            install_results
        }));

        let mut all_failed = false; // repakxtra: a failure toast went out, nothing installed
        let mut done: Vec<serde_json::Value> = Vec::new(); // repakxtra: the rows that installed, by the name each was asked for
        let mut partly_failed: Vec<serde_json::Value> = Vec::new(); // repakxtra: install_complete names them (and their source), the frontend says it
        match result {
            Ok(install_results) => {
                done = installable_mods.iter().filter(|m| m.enabled).zip(&install_results)
                    .filter(|(m, r)| r.success && m.source == r.source && m.mod_name == r.mod_name)
                    .map(|(m, r)| {
                        let pak = mod_directory.join(&m.install_subfolder).join(format!("{}.pak", r.mod_name));
                        serde_json::json!({ "name": r.requested, "source": r.source, "index": m.request_index,
                            "outputPath": xtra_update_path(&pak, m.install_off) })
                    }).collect();
                let total = install_results.len();
                let failed: Vec<&crate::install_mod::install_mod_logic::ModInstallResult> =
                    install_results.iter().filter(|r| !r.success).collect();
                let failed_count = failed.len();
                if total == 0 && same_count > 0 {
                    // repakxtra: every mod was already installed: xtra_install_same said so, nothing failed
                } else if total == 0 {
                    let msg = "No mods were processed.".to_string();
                    window_for_logs.emit("install_log", &msg).ok();
                    toast_events::emit_installation_failed(&window_for_logs, &msg);
                    all_failed = true;
                } else if failed_count == total {
                    // All failed
                    let first_err = failed
                        .first()
                        .and_then(|r| r.error.clone())
                        .unwrap_or_else(|| "Unknown error".to_string());
                    let msg = format!(
                        "Installation failed for all {} mod(s). First error: {}",
                        total, first_err
                    );
                    window_for_logs.emit("install_log", &msg).ok();
                    toast_events::emit_installation_failed(&window_for_logs, &msg);
                    all_failed = true;
                } else if failed_count > 0 {
                    // Partial. repakxtra: no failure toast, install_complete names them: the mods that did install keep
                    // their tags and loadouts, and the one toast says how many went in
                    let names: Vec<String> = failed.iter().map(|r| r.mod_name.clone()).collect();
                    let msg = format!(
                        "Partial install: {} of {} mod(s) failed: {}",
                        failed_count,
                        total,
                        names.join(", ")
                    );
                    window_for_logs.emit("install_log", &msg).ok();
                    partly_failed = failed.iter().map(|r| serde_json::json!({ "name": r.mod_name, "requested": r.requested, "source": r.source.to_string_lossy() })).collect();
                } else if !unmapped_names.is_empty() {
                    // repakxtra: every mod that mapped went in, but a path gave none: said as partial, as its toast is
                    window_for_logs.emit("install_log", format!("Partial install: {} path(s) gave no mod: {}", unmapped_names.len(), unmapped_names.join(", "))).ok();
                } else {
                    window_for_logs
                        .emit("install_log", "Installation completed successfully!")
                        .ok();
                }
            }
            Err(e) => {
                let msg = if let Some(s) = e.downcast_ref::<&str>() {
                    format!("PANIC: {}", s)
                } else if let Some(s) = e.downcast_ref::<String>() {
                    format!("PANIC: {}", s)
                } else {
                    "PANIC: Unknown error".to_string()
                };
                window_for_logs.emit("install_log", &msg).ok();
                toast_events::emit_installation_failed(&window_for_logs, &msg);
                all_failed = true;
                error!("Installation thread panicked!");
            }
        }
        if !all_failed { partly_failed.extend(unmapped); } // repakxtra: in the result unless nothing installed
        // repakxtra: after any failure toast above (events reach the window in order), with the mods that failed
        xtra_vfx_names::note_installed(&done.iter().filter_map(|d| d["outputPath"].as_str().map(PathBuf::from)).collect::<Vec<_>>());
        drop(_mutation); // every mod is in place, and a listing begun during a mod change waits for another
        {
            let mut finished = reported_by_install.lock().unwrap_or_else(|e| e.into_inner());
            window_for_logs.emit("install_complete", serde_json::json!({ "failed": partly_failed, "done": done, "all_failed": all_failed, "request": request })).ok();
            *finished = true;
        }

        // --- CLEANUP TEMP HYBRID FOLDERS ---
        // Only our own merge folders: a user's folder with the same prefix must survive
        let merge_temp_base = std::env::temp_dir().join("repak-x").join("hybrid"); // repakxtra: xtra_vfx::run_work_dir
        for path in unique_paths {
            if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                if !file_name.is_empty() && path.parent() == Some(merge_temp_base.as_path()) {
                    if let Err(e) = std::fs::remove_dir_all(&path) {
                        let _ = window_for_logs.emit(
                            "install_log",
                            format!(
                                "Failed to clean up temp hybrid folder {}: {}",
                                path.display(),
                                e
                            ),
                        );
                    } else {
                        let _ = window_for_logs.emit(
                            "install_log",
                            format!("Cleaned up temp hybrid folder {}", path.display()),
                        );
                    }
                }
            }
        }
    });

    // Monitor progress
    // repakxtra: emits only when the count moved, so a long install does not re-render the window 10 times a second
    std::thread::spawn(move || {
        let mut last = i32::MIN;
        loop {
            let current = counter_clone.load(std::sync::atomic::Ordering::SeqCst);
            {
                let finished = reported.lock().unwrap_or_else(|e| e.into_inner());
                if *finished {
                    break; // repakxtra: the install thread sent install_complete itself, after its results
                }
                if current != last && current >= 0 { // repakxtra: -255 is the done mark, never a percent
                    last = current;
                    let progress = (current as f32 / total as f32) * 100.0;
                    window_clone.emit("install_progress", progress).ok();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });

    Ok(())
    }).await
}

/// repakxtra: which file a delete of `path` takes (its .pak, or the .bak_repak beside it when the other is gone) and
/// every file that goes with it. The .utoc and .ucas stay while an on and an off copy share them. Reads only.
fn delete_set(path: &str) -> (PathBuf, Vec<PathBuf>) {
    let path_buf = PathBuf::from(path);
    // Determine the actual file to delete - check both .pak and .bak_repak variants
    let (actual_path, is_disabled) = if path_buf.exists() {
        (path_buf.clone(), path.ends_with(".bak_repak"))
    } else if path.ends_with(".pak") {
        // The .pak file doesn't exist, check if there's a disabled version (.bak_repak)
        let disabled_path = crate::xtra_bundle::companion(&path_buf, "bak_repak"); // repakxtra: X.pak.pak's, never X's
        if disabled_path.exists() {
            log::info!("Found disabled mod at: {:?}", disabled_path);
            (disabled_path, true)
        } else {
            (path_buf.clone(), false)
        }
    } else if path.ends_with(".bak_repak") {
        // The .bak_repak doesn't exist, check if there's an enabled version (.pak)
        let enabled_path =
            PathBuf::from(format!("{}.pak", path.trim_end_matches(".pak.bak_repak")));
        if enabled_path.exists() {
            log::info!("Found enabled mod at: {:?}", enabled_path);
            (enabled_path, false)
        } else {
            (path_buf.clone(), true)
        }
    } else {
        (path_buf.clone(), false)
    };

    log::info!(
        "Attempting to delete: {:?} (is_disabled: {})",
        actual_path,
        is_disabled
    );

    // repakxtra: the files to go are gathered first and moved as one set below
    let mut doomed: Vec<PathBuf> = Vec::new();
    if actual_path.exists() {
        doomed.push(actual_path.clone());
    } else {
        log::warn!("Main mod file does not exist: {:?}", actual_path);
    }

    // An enabled and a disabled copy of the same mod can sit side by side (e.g. a
    // new export dropped next to a disabled one). They share the IoStore files, so
    // those must outlive the copy being deleted.
    // repakxtra: by the whole ending, so a .pak.bak_repak takes its .utoc and .ucas along and keeps those it shares
    if let Some(sibling_path) = crate::xtra_bundle::other_mains(&actual_path).first() {
        log::info!(
            "Keeping IoStore files, still used by: {:?}",
            sibling_path
        );
    } else {
        // Delete associated IoStore files (.ucas and .utoc)
        doomed.extend(["ucas", "utoc"].iter().map(|x| crate::xtra_bundle::companion(&actual_path, x)).filter(|p| p.exists()));
    }

    (actual_path, doomed)
}

#[tauri::command]
async fn delete_mod(
    path: String,
    trash_id: Option<String>, // repakxtra: one trash folder per deletion, named by the frontend's Undo
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let _one = xtra_trash::ONE_MOVE.lock().await; // repakxtra: never beside a restore
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let state = state.inner().clone();
    crate::blocking(move || {
    log::info!("delete_mod called with path: {}", path);
    let trash = xtra_trash::reserve(trash_id)?; // repakxtra: undoable delete

    let (actual_path, doomed) = delete_set(&path);
    if let Err(e) = crate::xtra_lock::change(&[&actual_path]) { // repakxtra: discard_all asks again
        xtra_trash::release_if_empty(&trash);
        return Err(e);
    }
    // repakxtra: nothing moves unless every file of the mod can (the game or another program can hold the .ucas alone)
    if let Err(e) = xtra_ops::all_free(&[actual_path.clone(), crate::xtra_bundle::companion(&actual_path, "utoc"), crate::xtra_bundle::companion(&actual_path, "ucas")]) {
        xtra_trash::release_if_empty(&trash);
        return Err(e);
    }

    // Invalidate cache for deleted path
    {
        let mut state_guard = state.lock().unwrap();
        state_guard.mod_details_cache.remove(&actual_path);
        xtra_details_cache::mark_dirty(); // repakxtra: the saved copy follows
    }

    // repakxtra: all of the mod goes to Recently deleted, or none of it (a file that cannot move puts the rest back)
    if doomed.contains(&actual_path) {
        let saved = xtra_trash::save_tags(&trash, &actual_path, &state.lock().unwrap());
        if let Err(e) = saved {
            xtra_trash::abandon(&trash);
            return Err(e);
        }
    }
    if let Err((p, e)) = xtra_trash::discard_all(&trash, &doomed.iter().map(|p| p.as_path()).collect::<Vec<_>>()) {
        let error_msg = xtra_ops::io(&e).unwrap_or_else(|| format!("Failed to delete {}: {}", p.display(), e));
        toast_events::emit_delete_failed(&window, &error_msg);
        return Err(error_msg);
    }
    if doomed.contains(&actual_path) {
        xtra_tags::deleted(&mut state.lock().unwrap(), &actual_path, save_state).map_err(|e| e.to_string())?;
    }
    xtra_trash::release_if_empty(&trash);
    log::info!("Deleted mod files: {:?}", doomed);
    xtra_activity::record("delete", &[path], &[], ""); // repakxtra: What changed?
    Ok(())
    }).await
}

/// Result of an update_mod operation
#[derive(Clone, Serialize, Deserialize)]
struct UpdateModResult {
    /// Path to the newly installed mod
    new_mod_path: String,
    /// repakxtra: every mod of the source that went in, an archive can bring more than the one that is replaced
    installed: Vec<PathBuf>,
    /// Whether the old mod was successfully deleted
    old_mod_deleted: bool,
    /// The preserved metadata that was applied
    preserved_enabled_state: bool,
    preserved_folder: Option<String>,
}

/// repakxtra: where an update's main file is: install_staged_as brings it in off when the old version was off.
fn xtra_update_path(pak: &Path, off: bool) -> PathBuf {
    if off { crate::xtra_bundle::companion(pak, "bak_repak") } else { pak.to_path_buf() }
}

/// Update (replace) an existing mod with new mod files.
/// This preserves the mod's metadata (folder location, enabled state, custom name, tags)
/// and replaces the old mod files with the new ones.
///
/// # Arguments
/// * `old_mod_path` - Path to the existing mod to be replaced
/// * `new_mod_source` - Path to the new mod files (can be .pak, .zip, .rar, .7z, or directory)
/// * `preserve_name` - If true, keeps the old mod's name; if false, uses the new mod's name
/// * `window` - Tauri window for emitting events
/// * `state` - Application state
#[tauri::command]
async fn update_mod(
    old_mod_path: String,
    new_mod_source: String,
    preserve_name: bool,
    #[allow(non_snake_case)] obfuscate: Option<bool>,
    expect: Option<crate::xtra_copy::CopyStamp>,
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<UpdateModResult, String> {
    crate::xtra_builtins::fixed_place(Path::new(&old_mod_path))?; // repakxtra
    let _exclusive = expect.as_ref().map(|_| crate::xtra_mutation::alone("the update")).transpose()?;
    let _mutation = if expect.is_none() { Some(crate::xtra_mutation::edit()?) } else { None };
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let state = state.inner().clone();
    crate::blocking(move || {
    info!(
        "update_mod called: old={}, new={}, preserve_name={}, obfuscate={:?}",
        old_mod_path, new_mod_source, preserve_name, obfuscate
    );

    let old_path = PathBuf::from(&old_mod_path);
    let new_source = PathBuf::from(&new_mod_source);

    // Validate new source exists
    if !new_source.exists() {
        let err = format!("New mod source does not exist: {}", new_mod_source);
        toast_events::emit_installation_failed(&window, &err);
        return Err(err);
    }

    // ========================================================================
    // Step 1: Gather metadata from the old mod
    // ========================================================================

    let guard = expect.map(|e| crate::xtra_copy::Guard::new(&old_path, e)).transpose()?;
    // Determine the actual old mod path (handle .pak vs .bak_repak)
    let (actual_old_path, was_disabled) = if old_path.exists() {
        (
            old_path.clone(),
            old_mod_path.ends_with(".bak_repak") || old_mod_path.ends_with(".pak_disabled"),
        )
    } else if old_mod_path.ends_with(".pak") {
        // Check for disabled versions
        let bak_repak_path = crate::xtra_bundle::companion(&old_path, "bak_repak"); // repakxtra: X.pak.pak's, never X's
        let pak_disabled_path = PathBuf::from(format!(
            "{}_disabled",
            old_mod_path.trim_end_matches(".pak")
        ));
        if bak_repak_path.exists() {
            (bak_repak_path, true)
        } else if pak_disabled_path.exists() {
            (pak_disabled_path, true)
        } else {
            return Err(format!("Old mod not found: {}", old_mod_path));
        }
    } else {
        return Err(format!("Old mod not found: {}", old_mod_path));
    };

    info!(
        "Actual old mod path: {:?}, was_disabled: {}",
        actual_old_path, was_disabled
    );

    // Get the old mod's folder (subfolder within mods directory)
    let game_path = {
        let state_guard = state.lock().unwrap();
        state_guard.game_path.clone()
    };

    let install_subfolder = subfolder_in(&game_path, &actual_old_path).inspect_err(|e| toast_events::emit_installation_failed(&window, e))?;

    info!("Preserved install subfolder: {}", install_subfolder);

    // Migrate the old mod's custom tags (repakxtra: moved only once the new version is in place, xtra_tags::renamed)

    // (Deprecated old metadata)
    let (old_custom_name, old_folder_id) = (None::<String>, None::<String>);

    info!(
        "Preserved metadata - custom_name: {:?}, folder_id: {:?}",
        old_custom_name, old_folder_id
    );

    // Get the old mod's full stem (handles .pak.bak_repak as well as .pak)
    let old_mod_name = crate::xtra_bundle::stem(
        actual_old_path.file_name().and_then(|s| s.to_str()).unwrap_or("Unknown"),
    )
    .to_string();
    let (old_special, old_priority) = crate::xtra_conflicts::rank_of(&actual_old_path);

    // ========================================================================
    // Step 2 (repakxtra): nothing is deleted up front. The install below builds the new version in a private folder
    // and swaps it in, moving a same-named old copy to Recently deleted. A new version under a different name leaves
    // the old one in place until the install succeeded (step 4 moves it then).
    // ========================================================================
    let old_files: Vec<PathBuf> = std::iter::once(actual_old_path.clone())
        .chain(crate::xtra_bundle::existing_companions(&actual_old_path))
        .collect();

    crate::xtra_lock::change(&[&actual_old_path])?; // repakxtra: before the new version is built

    // ========================================================================
    // Step 3: Install the new mod
    // ========================================================================

    info!("Installing new mod from: {:?}", new_source);

    // Determine the mod name to use, preserving the replaced mod's exact priority and Special (!) state
    let mod_name = if preserve_name {
        old_custom_name.clone().unwrap_or(old_mod_name.clone())
    } else {
        let raw_name = new_source.file_name().and_then(|s| s.to_str()).unwrap_or("NewMod");
        let stripped = crate::xtra_bundle::stem(raw_name);
        let new_stem = if stripped == raw_name {
            new_source.file_stem().and_then(|s| s.to_str()).unwrap_or("NewMod")
        } else {
            stripped
        };
        crate::xtra_conflicts::priority_stem(new_stem, old_priority, Some(old_special))
    };

    // Use the existing install_mods logic
    use crate::install_mod::map_paths_to_mods;
    use std::sync::atomic::{AtomicBool, AtomicI32};
    use std::sync::Arc as StdArc;

    let mod_directory = game_path; // the one the old mod was found in, also when another is picked meanwhile
    // Use per-update obfuscate param if provided; fallback to false
    let obfuscate = obfuscate.unwrap_or(false);

    let paths = vec![new_source.clone()];
    let mut installable_mods = map_paths_to_mods(&paths);
    one_replacement(&installable_mods).inspect_err(|e| toast_events::emit_installation_failed(&window, e))?;
    if guard.is_some() && (installable_mods.len() != 1 || !old_path.starts_with(&mod_directory)) {
        return Err("The installed copy or its replacement changed. Check the Library and try again.".into());
    }

    if installable_mods.is_empty() {
        let err = "Failed to parse new mod source - no valid mods found";
        toast_events::emit_installation_failed(&window, err);
        return Err(err.to_string());
    }

    // Apply settings to the installable mod
    if let Some(installable) = installable_mods.get_mut(0) {
        installable.mod_name = mod_name.clone();
        installable.keep_exact_name = true;
        installable.install_subfolder = install_subfolder.clone();
        installable.obfuscate = obfuscate;
        // repakxtra: the old version goes in the same swap the new one comes in, off when it was off
        installable.replaces = old_files.clone();
        installable.install_off = was_disabled;
        installable.guard = guard;
    }

    // Install synchronously for update operation (we need to know the result)
    let installed_counter = StdArc::new(AtomicI32::new(0));
    let stop_flag = StdArc::new(AtomicBool::new(false));

    let window_clone = window.clone();
    window_clone
        .emit(
            "install_log",
            format!("[Update] Replacing mod: {}", old_mod_name),
        )
        .ok();
    window_clone
        .emit(
            "install_log",
            format!("[Update] New source: {}", new_mod_source),
        )
        .ok();

    use crate::install_mod::install_mod_logic::install_mods_in_viewport;

    crate::xtra_lock::change(&[&actual_old_path])?; // repakxtra: both versions side by side is no update
    let update_results = install_mods_in_viewport(
        &mut installable_mods,
        &mod_directory,
        &installed_counter,
        &stop_flag,
    );

    // If any mod failed in the update, surface the error instead of pretending it worked
    if let Some(failed) = update_results.first().filter(|r| !r.success) {
        let err_msg = failed
            .error
            .clone()
            .unwrap_or_else(|| "Unknown error".to_string());
        if crate::xtra_lock::refused(&err_msg) { return Err(err_msg) } // repakxtra: the shared dialog
        let msg = format!("Update failed for '{}': {}", failed.mod_name, crate::xtra_lock::plain(err_msg));
        window_clone.emit("install_log", &msg).ok();
        toast_events::emit_installation_failed(&window_clone, &msg);
        return Err(msg);
    }

    // ========================================================================
    // Step 4: Apply preserved metadata to the new mod
    // ========================================================================

    // Determine the new mod's path
    // repakxtra: the name install_mods gave it (mod_name may already end in _9999999_P: it came from the old file)
    let new_mod_filename = format!("{}.pak", installable_mods.first().map_or_else(|| crate::install_mod::install_mod_logic::normalize_mod_base_name(&mod_name, crate::install_mod::install_mod_logic::BASE_MOD_NINES), |m| m.mod_name.clone()));
    let new_mod_path = if install_subfolder.is_empty() {
        mod_directory.join(&new_mod_filename)
    } else {
        mod_directory
            .join(&install_subfolder)
            .join(&new_mod_filename)
    };

    // repakxtra: the old files went to Recently deleted in the swap that brought the new ones in (install_staged_as), off
    // when the old version was off
    let new_mod_path = xtra_update_path(&new_mod_path, was_disabled);
    let old_deleted = true;
    if !new_mod_path.exists() {
        return Err(format!("The update was installed, but {} is not where it should be. Look in the Library for it.", new_mod_path.display()));
    }

    {
        let mut state_guard = state.lock().unwrap();
        if xtra_tags::renamed(&mut state_guard, &actual_old_path, &new_mod_path, false) { // repakxtra
            let _ = save_state(&state_guard);
        }
    }

    info!("Expected new mod path: {:?}", new_mod_path);

    // Metadata updates removed (deprecated)

    // Emit success event
    toast_events::emit_success(
        &window,
        "Mod updated",
        format!("Successfully replaced mod: {}", mod_name),
    );
    window.emit("install_complete", ()).ok();

    info!("update_mod completed successfully");
    xtra_activity::record("replace", &[new_mod_path.to_string_lossy().to_string()], &[], if old_deleted { "" } else { "kept" }); // repakxtra: What changed? (kept: the old copy is still there)

    let installed: Vec<PathBuf> = installable_mods.iter().filter(|m| m.enabled).zip(&update_results).filter(|(_, r)| r.success)
        .map(|(m, r)| xtra_update_path(&mod_directory.join(&m.install_subfolder).join(format!("{}.pak", r.mod_name)), m.install_off)).collect();
    xtra_vfx_names::note_installed(&installed);
    Ok(UpdateModResult {
        installed,
        new_mod_path: new_mod_path.to_string_lossy().to_string(),
        old_mod_deleted: old_deleted,
        preserved_enabled_state: was_disabled,
        preserved_folder: if install_subfolder.is_empty() {
            None
        } else {
            Some(install_subfolder)
        },
    })
    }).await
}

#[tauri::command]
async fn open_in_explorer(path: String) -> Result<(), String> {
    let path_buf = PathBuf::from(&path);

    info!("open_in_explorer called: path={}", path);

    if !path_buf.exists() {
        return Err(format!("Path does not exist: {}", path_buf.display()));
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        // On Windows, use explorer.exe with /select, to highlight the file
        // The path must be quoted if it contains spaces, and use backslashes
        let canonical_path = path_buf.canonicalize().unwrap_or_else(|_| path_buf.clone());

        // Remove the \\?\ prefix that canonicalize adds on Windows
        let path_str = canonical_path.to_string_lossy();
        let clean_path = if path_str.starts_with(r"\\?\") {
            path_str[4..].to_string()
        } else {
            path_str.to_string()
        };

        info!("open_in_explorer: using path={}", clean_path);

        // Open folders themselves; keep selecting individual files for existing callers.
        let mut explorer = std::process::Command::new("explorer.exe");
        if path_buf.is_dir() { explorer.arg(&clean_path); }
        else { explorer.raw_arg(format!("/select,\"{}\"", clean_path)); }
        explorer.spawn()
            .map_err(|e| format!("Failed to open explorer: {}", e))?;
    }

    #[cfg(target_os = "macos")]
    {
        // On macOS, use open -R to reveal the file in Finder
        let mut finder = std::process::Command::new("open");
        if path_buf.is_file() { finder.arg("-R"); }
        finder.arg(&path_buf).spawn()
            .map_err(|e| format!("Failed to open Finder: {}", e))?;
    }

    #[cfg(target_os = "linux")]
    {
        // On Linux, open the parent directory
        let dir_to_open = if path_buf.is_file() {
            path_buf
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or(path_buf.clone())
        } else {
            path_buf.clone()
        };
        std::process::Command::new("xdg-open")
            .arg(&dir_to_open)
            .spawn()
            .map_err(|e| format!("Failed to open file manager: {}", e))?;
    }

    Ok(())
}

/// repakxtra: the text rides in an environment variable, never in the command line, so no quote in a mod or folder
/// name (PowerShell also ends a string at U+2018 to U+201B) can turn part of it into a command.
#[cfg(target_os = "windows")]
fn clipboard_command(script: &str, text: &str) -> std::process::Command {
    let mut c = std::process::Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-Command", script]).env("REPAKXTRA_CLIP", text);
    c
}

/// repakxtra: a console program the app or a test starts (cmd, icacls, ping, powershell), in a console of its own with no
/// window. A run without a console (the app, or an agent or an editor starting the tests detached) otherwise opens an empty
/// terminal for each. Every new process in xtra_*.rs starts here (the lint step in check.ps1).
pub(crate) fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

#[cfg(all(test, target_os = "windows"))]
mod hidden_command_tests {
    #[test]
    fn a_test_helper_gets_a_console_of_its_own_with_no_window() {
        // without CREATE_NO_WINDOW the child shares this run's console, or opens a console window when the run has none
        let script = "Add-Type -Namespace RX -Name Con -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern uint GetConsoleProcessList(uint[] l, uint n); [DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetConsoleWindow();'
$l = New-Object uint32[] 64; $n = [RX.Con]::GetConsoleProcessList($l, 64)
if ($n -lt 1 -or $n -gt 64) { \"list $n\" }
elseif ($l[0..($n - 1)] -contains [uint32]$env:RX_PARENT) { 'shared' }
elseif ([RX.Con]::GetConsoleWindow() -ne [System.IntPtr]::Zero) { 'window' }
else { 'own' }";
        let out = super::hidden_command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env_remove("PSModulePath").env("RX_PARENT", std::process::id().to_string()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "own", "{}", String::from_utf8_lossy(&out.stderr));
    }
}

#[cfg(all(test, target_os = "windows"))]
mod clipboard_tests {
    #[test]
    fn a_curly_quote_in_a_name_is_copied_as_text_and_nothing_runs() {
        use std::os::windows::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran.txt");
        let out = dir.path().join("out.txt");
        let text = format!("C:\\mods\\Bob\u{2019};New-Item -Path '{}';\u{2018}_9999999_P.pak", marker.display());
        let mut c = super::clipboard_command("Set-Content -LiteralPath $env:OUT -Value $env:REPAKXTRA_CLIP -Encoding UTF8 -NoNewline", &text);
        assert!(!c.get_args().any(|a| a.to_string_lossy().contains("New-Item")));
        assert!(c.env("OUT", &out).creation_flags(0x0800_0000).status().unwrap().success()); // CREATE_NO_WINDOW, as copy_to_clipboard
        assert!(!marker.exists(), "part of the name ran as a command");
        assert_eq!(std::fs::read_to_string(&out).unwrap().trim_start_matches('\u{feff}'), text);
    }
}

#[tauri::command]
async fn copy_to_clipboard(text: String, window: Window) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        let status = clipboard_command("Set-Clipboard -Value $env:REPAKXTRA_CLIP", &text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000) // CREATE_NO_WINDOW - prevents PowerShell window from showing
            .status()
            .map_err(|e| format!("Failed to copy to clipboard: {}", e))?;
        if !status.success() {
            return Err("Failed to copy to clipboard".to_string());
        }
    }

    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to copy to clipboard: {}", e))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| format!("Failed to write to clipboard: {}", e))?;
        }

        child
            .wait()
            .map_err(|e| format!("Failed to copy to clipboard: {}", e))?;
    }

    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};

        // Try xclip first, then xsel
        let result = Command::new("xclip")
            .args(["-selection", "clipboard"])
            .stdin(Stdio::piped())
            .spawn();

        match result {
            Ok(mut child) => {
                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(text.as_bytes())
                        .map_err(|e| format!("Failed to write to clipboard: {}", e))?;
                }
                child
                    .wait()
                    .map_err(|e| format!("Failed to copy to clipboard: {}", e))?;
            }
            Err(_) => {
                let mut child = Command::new("xsel")
                    .args(["--clipboard", "--input"])
                    .stdin(Stdio::piped())
                    .spawn()
                    .map_err(|e| {
                        format!(
                            "Failed to copy to clipboard (neither xclip nor xsel available): {}",
                            e
                        )
                    })?;

                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(text.as_bytes())
                        .map_err(|e| format!("Failed to write to clipboard: {}", e))?;
                }
                child
                    .wait()
                    .map_err(|e| format!("Failed to copy to clipboard: {}", e))?;
            }
        }
    }

    // Emit an event to notify the frontend that the copy was successful
    let _ = window.emit("clipboard-copied", text);

    Ok(())
}

/// True when `a` and `b` are the same path except for letter case (e.g.
/// "banners" vs "BANNERS"). Used to recognize a case-only rename, which
/// `Path::exists()` can't distinguish from a genuine name collision on a
/// case-insensitive filesystem (Windows, and macOS by default).
fn is_case_only_rename(a: &Path, b: &Path) -> bool {
    a != b && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Renames a mod's main file together with its .utoc and .ucas (also in their off forms). The set always shares one name:
/// it moves whole or not at all, also when the app is closed in between (xtra_bundle::move_all).
fn rename_mod_files(old: &Path, new: &Path) -> Result<(), String> {
    crate::xtra_bundle::can_move(old, new)?;
    // a container left under the new name would become this mod's
    for x in crate::xtra_bundle::PARTS {
        let there = crate::xtra_bundle::companion(new, x);
        if there.exists() && !crate::xtra_bundle::same_name(&there, &crate::xtra_bundle::companion(old, x)) {
            return Err(format!("{} already exists", there.display()));
        }
    }
    crate::xtra_lock::change(&[old, new])?;
    crate::xtra_bundle::move_all(&crate::xtra_bundle::set_moves(old, new))
}

/// Where a rename puts a mod: its new name, the priority ending it had (_9999999_P when it had none), and its on or off ending.
struct RenamePlan {
    old_stem: String,
    new_stem: String,
    new_path: PathBuf,
    /// a mod's main file, whose .utoc and .ucas move with it
    is_pak_type: bool,
}

fn plan_rename(old: &Path, new_name: &str) -> RenamePlan {
    let is_pak_type = crate::xtra_bundle::is_main(old);
    let old_stem = if is_pak_type { crate::xtra_bundle::stem_of(old) } else { old.file_stem().unwrap_or_default().to_string_lossy().to_string() };
    let priority = regex_lite::Regex::new(r"(_\d+_P)+$").unwrap();
    let new_stem = if priority.is_match(new_name) {
        new_name.to_string()
    } else {
        format!("{new_name}{}", priority.find(&old_stem).map_or("_9999999_P", |m| m.as_str()))
    };
    let new_file_name = match old.extension() {
        Some(ext) => format!("{new_stem}.{}", ext.to_string_lossy()),
        None => new_stem.clone(),
    };
    RenamePlan { old_stem, new_stem, new_path: old.with_file_name(new_file_name), is_pak_type }
}

fn rename_planned(old: &Path, new: &Path, is_pak_type: bool, overwrite: bool) -> Result<(), String> {
    if overwrite {
        replace_mod_files(old, new)
    } else if is_pak_type {
        rename_mod_files(old, new)
    } else {
        crate::xtra_lock::change(&[old, new])?;
        crate::xtra_bundle::move_all(&[(old.to_path_buf(), new.to_path_buf())])
    }
}

/// The folder of an installed mod under the mods folder, '' for its root. A mod of another install is refused: its new version would land here.
fn subfolder_in(mods: &Path, file: &Path) -> Result<String, String> {
    file.parent().and_then(|p| p.strip_prefix(mods).ok()).map(|p| p.to_string_lossy().replace('\\', "/"))
        .ok_or_else(|| "This mod is not in the mods folder set in Settings, so nothing was changed. Check the Library and try again.".into())
}

/// Like [`rename_mod_files`], but any mod already at `new` goes to Recently deleted, with its .utoc and .ucas, so none
/// are left paired with the wrong mod. All of it comes back when the rename fails or is cut short.
fn replace_mod_files(old: &Path, new: &Path) -> Result<(), String> {
    use crate::xtra_bundle::{companion, same_name, PARTS};
    if same_name(old, new) {
        return rename_mod_files(old, new);
    }
    crate::xtra_bundle::can_move(old, new)?; // before the mod there is set aside
    // repakxtra: an on or off copy of the mod at `new` shares its .utoc and .ucas, which replacing would take from it
    for ext in ["pak", "bak_repak", "pak_disabled", "pak.bak_repak"] {
        let other = companion(new, ext);
        if other.exists() && !same_name(&other, new) && !same_name(&other, old) {
            return Err(format!("{} is an on or off copy of the mod there, so nothing was replaced", other.display()));
        }
    }
    crate::xtra_lock::change(&[old, new])?; // repakxtra: before the mod there is set aside
    // repakxtra: never the mod's own .utoc and .ucas, which it can share with `new` (Name.pak.bak_repak, Name.bak_repak)
    let parts = PARTS.iter().map(|x| companion(new, x)).filter(|p| !PARTS.iter().any(|x| same_name(&companion(old, x), p)));
    let there: Vec<PathBuf> = std::iter::once(new.to_path_buf()).chain(parts).collect();
    crate::xtra_bundle::replace_all_retiring(&crate::xtra_bundle::set_moves(old, new), &there).map(|_| ())
}

#[cfg(test)]
mod toggle_and_delete_tests {
    use super::{delete_set, toggle_file};

    fn folder(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for f in files { std::fs::write(dir.path().join(f), f).unwrap() }
        dir
    }

    #[test]
    fn a_toggle_renames_one_file_and_back() {
        let dir = folder(&["M_P.pak", "M_P.utoc", "M_P.ucas"]);
        let p = |n: &str| dir.path().join(n);
        assert_eq!(toggle_file(&p("M_P.pak"), false).unwrap(), p("M_P.bak_repak"));
        assert!(!p("M_P.pak").exists() && p("M_P.bak_repak").exists());
        assert!(p("M_P.utoc").exists() && p("M_P.ucas").exists(), "the IoStore files stay where they are");
        assert_eq!(toggle_file(&p("M_P.bak_repak"), false).unwrap(), p("M_P.pak"));
        assert_eq!(std::fs::read_to_string(p("M_P.pak")).unwrap(), "M_P.pak", "the same file, renamed");
        // an older Repak's off name turns on as the .pak its .utoc belongs to, never as .pak.pak
        let dir = folder(&["M.v2_P.pak.bak_repak", "M.v2_P.utoc"]);
        let p = |n: &str| dir.path().join(n);
        assert_eq!(toggle_file(&p("M.v2_P.pak.bak_repak"), false).unwrap(), p("M.v2_P.pak"));
        assert_eq!(crate::xtra_bundle::companion(&p("M.v2_P.pak"), "utoc"), p("M.v2_P.utoc"));
        assert_eq!(toggle_file(&p("M.v2_P.pak"), false).unwrap(), p("M.v2_P.bak_repak"));
    }

    #[test]
    fn a_toggle_never_replaces_the_other_copy() {
        let dir = folder(&["M_P.pak", "M_P.bak_repak"]);
        let p = |n: &str| dir.path().join(n);
        assert!(toggle_file(&p("M_P.pak"), false).unwrap_err().contains("Both an on and an off copy"));
        assert_eq!(std::fs::read_to_string(p("M_P.bak_repak")).unwrap(), "M_P.bak_repak", "the off copy is untouched");
        assert!(toggle_file(&p("Gone_P.pak"), false).is_err(), "a missing file fails without touching anything");
        let old = folder(&["M_P.pak", "M_P.pak.bak_repak"]);
        assert!(toggle_file(&old.path().join("M_P.pak"), true).is_err(), "two off copies are never made, nothing would be replaced");
        for n in ["M_P.pak", "M_P.pak.bak_repak"] {
            assert!(toggle_file(&old.path().join(n), false).unwrap_err().contains("Both an on and an off copy of M_P are"), "{n}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_loaded_mod_is_never_switched_renamed_replaced_or_reranked() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas", "B_P.pak", "B_P.utoc"]);
        let before = f.tree();
        let (a, b, c) = (f.p("A_9999999_P.pak"), f.p("B_P.pak"), f.p("C_P.pak"));
        let all_refused = || {
            assert!(toggle_file(&a, true).is_err());
            assert!(super::rename_mod_files(&a, &c).is_err());
            assert!(super::replace_mod_files(&a, &b).is_err());
            assert!(super::replace_mod_files(&b, &a).is_err(), "the mod in the way is the loaded one");
            assert!(super::rename_priority(&a, 3, None).is_err_and(|e| crate::xtra_ops::tagged(&e)));
            assert!(super::recompress_pak_file(&a).is_err_and(|e| crate::xtra_ops::tagged(&e)));
            assert!(super::recompress_iostore_staged(&f.p("A_9999999_P.utoc")).is_err_and(|e| crate::xtra_ops::tagged(&e)));
            assert!(crate::xtra_lock::folder(&f.mods).is_err());
            assert_eq!(f.tree(), before);
        };
        f.loaded(&["A_9999999_P"]);
        f.run(all_refused);
        f.state("mounted|../../../Marvel/Content/Paks/~mods/A_9999999_P.pak");
        f.run(all_refused);
        // replace: pressed between the mod in the way being set aside and the rename, which then puts it back
        pressed_after(&f, 1, &["A_9999999_P"], || assert!(super::replace_mod_files(&b, &a).is_err()));
        assert_eq!(f.tree(), before);
        f.loaded(&["A_9999999_P"]);
        f.run(|| assert!(super::rename_mod_files(&b, &c).is_ok(), "a mod that is not loaded changes"));
    }

    #[test]
    fn a_delete_takes_the_mod_and_its_iostore_files() {
        let dir = folder(&["M_P.pak", "M_P.utoc", "M_P.ucas", "Other_P.pak"]);
        let p = |n: &str| dir.path().join(n);
        let (actual, mut doomed) = delete_set(p("M_P.pak").to_str().unwrap());
        doomed.sort();
        assert_eq!(actual, p("M_P.pak"));
        assert_eq!(doomed, vec![p("M_P.pak"), p("M_P.ucas"), p("M_P.utoc")]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4, "deciding deletes nothing");
    }

    #[test]
    fn a_delete_finds_the_off_copy_and_keeps_shared_files() {
        // asked for the .pak that is now off: the .bak_repak goes with its IoStore files
        let off = folder(&["M_P.bak_repak", "M_P.utoc", "M_P.ucas"]);
        let p = |n: &str| off.path().join(n);
        let (actual, mut doomed) = delete_set(p("M_P.pak").to_str().unwrap());
        doomed.sort();
        assert_eq!(actual, p("M_P.bak_repak"));
        assert_eq!(doomed, vec![p("M_P.bak_repak"), p("M_P.ucas"), p("M_P.utoc")]);
        // an on and an off copy side by side share the IoStore files: deleting one keeps them
        let both = folder(&["M_P.pak", "M_P.bak_repak", "M_P.utoc", "M_P.ucas"]);
        let q = |n: &str| both.path().join(n);
        assert_eq!(delete_set(q("M_P.pak").to_str().unwrap()).1, vec![q("M_P.pak")]);
        assert_eq!(delete_set(q("M_P.bak_repak").to_str().unwrap()).1, vec![q("M_P.bak_repak")]);
        // an older Repak's off name: its IoStore files go with it, unless an on copy shares them
        let old = folder(&["M.v2_P.pak.bak_repak", "M.v2_P.utoc", "M.v2_P.ucas"]);
        let o = |n: &str| old.path().join(n);
        assert_eq!(delete_set(o("M.v2_P.pak.bak_repak").to_str().unwrap()).1, vec![o("M.v2_P.pak.bak_repak"), o("M.v2_P.ucas"), o("M.v2_P.utoc")]);
        std::fs::write(o("M.v2_P.pak"), "on").unwrap();
        assert_eq!(delete_set(o("M.v2_P.pak.bak_repak").to_str().unwrap()).1, vec![o("M.v2_P.pak.bak_repak")]);
        assert_eq!(delete_set(o("M.v2_P.pak").to_str().unwrap()).1, vec![o("M.v2_P.pak")]);
    }

    #[test]
    fn priority_above_seven_only_preserves_an_existing_special_change() {
        let dir = folder(&["Old_99999999999999_P.pak"]);
        let old = dir.path().join("Old_99999999999999_P.pak");
        assert!(super::priority_target_path(&old, 8, None).is_err());
        assert!(super::priority_target_path(&old, 9, Some(true)).is_err());
        assert_eq!(super::priority_target_path(&old, 8, Some(true)), Ok(Some(dir.path().join("!Old_99999999999999_P.pak"))));
    }

    #[test]
    fn a_priority_change_moves_the_set_and_special_is_only_the_bang() {
        let dir = folder(&["My Skin_9999999_P.pak", "My Skin_9999999_P.utoc", "My Skin_9999999_P.ucas", "Off_9999999_P.bak_repak"]);
        let p = |n: &str| dir.path().join(n);
        let names = || { let mut v: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect(); v.sort(); v };
        let some = |n: &str| Ok(Some(p(n)));
        assert_eq!(super::rename_priority(&p("My Skin_9999999_P.pak"), 3, None), some("My Skin_14999999_P.pak"));
        assert_eq!(names(), ["My Skin_14999999_P.pak", "My Skin_14999999_P.ucas", "My Skin_14999999_P.utoc", "Off_9999999_P.bak_repak"], "the .utoc and .ucas follow");
        assert_eq!(super::rename_priority(&p("My Skin_14999999_P.pak"), 3, Some(true)), some("!My Skin_14999999_P.pak"));
        assert!(p("!My Skin_14999999_P.ucas").exists(), "Special adds ! to the whole set");
        assert_eq!(super::rename_priority(&p("!My Skin_14999999_P.pak"), 3, Some(true)), Ok(None), "no change");
        assert_eq!(super::rename_priority(&p("!My Skin_14999999_P.pak"), 0, None), some("!My Skin.pak"), "Unranked keeps the !");
        assert_eq!(super::rename_priority(&p("!My Skin.pak"), 0, Some(false)), some("My Skin.pak"));
        assert_eq!(names(), ["My Skin.pak", "My Skin.ucas", "My Skin.utoc", "Off_9999999_P.bak_repak"], "Special off takes only the !");
        assert_eq!(super::rename_priority(&p("Off_9999999_P.bak_repak"), 2, None), some("Off_10299999_P.bak_repak"), "an off mod stays off");
        // a mod whose own name ends in .pak: unranked and off it is X.pak.pak.bak_repak, X.pak.bak_repak is the mod X
        std::fs::write(p("X.pak_9999999_P.bak_repak"), "x").unwrap();
        assert_eq!(super::rename_priority(&p("X.pak_9999999_P.bak_repak"), 0, None), some("X.pak.pak.bak_repak"));
        assert_eq!(crate::xtra_bundle::flipped(&p("X.pak.pak.bak_repak")), p("X.pak.pak"));
        assert_eq!(super::rename_priority(&p("X.pak.pak.bak_repak"), 1, None), some("X.pak_9999999_P.pak.bak_repak"));
        std::fs::write(p("X.bak_repak"), "the mod X").unwrap();
        assert_eq!(delete_set(p("X.pak.pak").to_str().unwrap()).1, Vec::<std::path::PathBuf>::new(), "never the mod X's off copy");
    }

    #[test]
    fn an_off_pak_bak_repak_keeps_its_whole_extension() {
        let dir = folder(&["Skin_9999999_P.pak.bak_repak", "Skin_9999999_P.utoc", "Skin_9999999_P.ucas"]);
        let p = |n: &str| dir.path().join(n);
        assert_eq!(crate::xtra_conflicts::rank_of(&p("Skin_9999999_P.pak.bak_repak")), (false, 1));
        assert_eq!(super::rename_priority(&p("Skin_9999999_P.pak.bak_repak"), 2, None), Ok(Some(p("Skin_10299999_P.pak.bak_repak"))));
        assert!(p("Skin_10299999_P.utoc").exists() && p("Skin_10299999_P.ucas").exists(), "its .utoc and .ucas follow");
        assert_eq!(super::rename_priority(&p("Skin_10299999_P.pak.bak_repak"), 2, Some(true)), Ok(Some(p("!Skin_10299999_P.pak.bak_repak"))));
    }

    #[test]
    fn a_mod_with_only_a_skin_table_still_needs_a_layout_check() {
        let mut details: super::ModDetails = serde_json::from_value(serde_json::json!({
            "mod_name": "Skin table", "mod_type": "Skin", "character_name": "", "category": "", "character_id": "",
            "file_count": 1, "total_size": 7, "files": [], "is_iostore": true,
            "is_encrypted": false, "has_blueprint": false, "is_hybrid": false
        })).unwrap();
        for table in ["MarvelHeroSkinTable", "MarvelSummonedSkinTable"] {
            details.files = vec![format!("Marvel/Content/Marvel/Data/DataTable/{table}.uasset")];
            assert!(details.has_layout_package());
        }
        details.files = vec!["Marvel/Content/Marvel/Characters/1016/Textures/T_Skin.uasset".into()];
        assert!(!details.has_layout_package());
    }

    #[test]
    fn library_reads_leave_the_complete_file_list_for_other_commands() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("Sample.pak");
        std::fs::write(&main, "fixture").unwrap();
        let mut details: super::ModDetails = serde_json::from_value(serde_json::json!({
            "mod_name": "Sample", "mod_type": "Skin", "character_name": "", "category": "", "character_id": "",
            "file_count": 2, "total_size": 7, "files": ["shown", "other"], "is_iostore": false,
            "is_encrypted": false, "has_blueprint": false, "is_hybrid": false
        })).unwrap();
        details.library_files = Some(vec!["shown".into()]);
        let mut app = super::AppState::default();
        app.mod_details_cache.insert(main.clone(), (super::mod_fingerprint(&main), details));
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        for _ in 0..2 {
            let brief = super::read_mod_details(&main, main.with_extension("utoc"), &state, true).unwrap();
            assert!(brief.files_partial && brief.library_files.is_none());
            assert_eq!(brief.files, ["shown"]);
            let full = super::compute_mod_details(&main, &state).unwrap();
            assert!(!full.files_partial);
            assert_eq!(full.files, ["shown", "other"]);
        }
        std::fs::remove_file(&main).unwrap();
        assert!(super::read_mod_details(&main, main.with_extension("utoc"), &state, true).is_err());
    }

    #[test]
    fn a_renamed_mod_keeps_its_cached_details_unless_two_copies_went() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("New_9999999_P.pak");
        std::fs::write(&new, "x").unwrap();
        let print = super::mod_fingerprint(&new);
        let details = |name: &str| -> super::ModDetails {
            serde_json::from_value(serde_json::json!({ "mod_name": name, "mod_type": "Skin", "character_name": "", "category": "", "character_id": "",
                "file_count": 1, "total_size": 1, "files": ["a"], "is_iostore": false, "is_encrypted": false, "has_blueprint": false, "is_hybrid": false })).unwrap()
        };
        let mut st = super::AppState::default();
        st.mod_details_cache.insert(dir.path().join("Old.pak"), (print, details("Old")));
        super::adopt_moved_details(&mut st, &new, &print);
        assert_eq!(st.mod_details_cache.get(&new).map(|e| e.1.mod_name.as_str()), Some("New_9999999_P"));
        assert!(!st.mod_details_cache.contains_key(&dir.path().join("Old.pak")));

        // two gone copies with that fingerprint: read again
        let mut two = super::AppState::default();
        two.mod_details_cache.insert(dir.path().join("A.pak"), (print, details("A")));
        two.mod_details_cache.insert(dir.path().join("B.pak"), (print, details("B")));
        super::adopt_moved_details(&mut two, &new, &print);
        assert!(!two.mod_details_cache.contains_key(&new));
        // an entry whose file is still there (a copy) is never taken
        let mut kept = super::AppState::default();
        let copy = dir.path().join("Copy.pak");
        std::fs::write(&copy, "x").unwrap();
        kept.mod_details_cache.insert(copy.clone(), (print, details("Copy")));
        super::adopt_moved_details(&mut kept, &new, &print);
        assert!(kept.mod_details_cache.contains_key(&copy) && !kept.mod_details_cache.contains_key(&new));
    }

    #[test]
    fn another_installed_mod_with_the_key_is_found() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("A")).unwrap();
        std::fs::create_dir_all(dir.path().join("B")).unwrap();
        let a_new = dir.path().join("A").join("!Skin.pak");
        let b_copy = dir.path().join("B").join("Skin.pak");
        std::fs::write(&a_new, "x").unwrap();
        std::fs::write(&b_copy, "x").unwrap();
        assert!(super::another_mod_uses_key(dir.path(), &a_new, "Skin", super::get_mod_key));
        std::fs::remove_file(&b_copy).unwrap();
        assert!(!super::another_mod_uses_key(dir.path(), &a_new, "Skin", super::get_mod_key));
    }
}

#[cfg(test)]
mod list_mods_tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A mods folder listed once, then its mod renamed outside the app (the records still have the old name).
    struct Renamed {
        _dir: tempfile::TempDir,
        mods: PathBuf,
        state: Arc<Mutex<AppState>>,
    }
    impl Renamed {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mods = dir.path().join("~mods");
            std::fs::create_dir_all(&mods).unwrap();
            std::fs::write(mods.join("zzListCap_9999999_P.pak"), b"mod").unwrap();
            let state = Arc::new(Mutex::new(AppState { game_path: mods.clone(), ..Default::default() }));
            assert!(!list_mods(&state, &|_| (), &|| false).unwrap()[0].relink_held);
            std::fs::rename(mods.join("zzListCap_9999999_P.pak"), mods.join("zzListHat_9999999_P.pak")).unwrap();
            Self { _dir: dir, mods, state }
        }
        /// The Mod Updater's window lists the folder at the same time and is first to the records.
        fn other_window(&self) {
            walk_mods(&self.state, &self.mods, None, &|_| (), &|| false, false).unwrap();
        }
        fn add(&self, name: &str) {
            std::fs::write(self.mods.join(name), b"new").unwrap();
        }
        /// The list while `during` runs at each step (with how many walks there were), and the walks it took.
        fn list(&self, during: impl Fn(ListStep, usize)) -> (Result<Vec<ModEntry>, String>, usize) {
            let walks = Cell::new(0);
            let list = list_mods(&self.state, &|step| {
                if step == ListStep::Walked {
                    walks.set(walks.get() + 1);
                }
                during(step, walks.get());
            }, &|| false);
            (list, walks.get())
        }
    }
    fn names(list: &[ModEntry]) -> Vec<String> {
        let mut v: Vec<String> = list.iter().map(|m| m.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
    const HAT: &str = "zzListHat_9999999_P.pak";

    #[test]
    fn crash_recovery_rejects_a_different_readable_folder() {
        let r = Renamed::new();
        let other = r.mods.with_extension("other");
        std::fs::create_dir(&other).unwrap();
        r.state.lock().unwrap().game_path = other;
        assert!(matches!(crash_test_mods(&r.state, &r.mods), Err(e) if e.contains("original mods folder")));
        r.state.lock().unwrap().game_path = r.mods.clone();
        assert_eq!(names(&crash_test_mods(&r.state, &r.mods).unwrap()), [HAT]);
    }

    #[test]
    fn crash_recovery_requires_a_directory() {
        let r = Renamed::new();
        let file = r.mods.join(HAT);
        r.state.lock().unwrap().game_path = file.clone();
        assert!(crash_test_mods(&r.state, &file).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn crash_recovery_preserves_saved_paths_across_windows_spellings() {
        let r = Renamed::new();
        for picked in [r.mods.to_string_lossy().replace('\\', "/"), r.mods.with_file_name("~MODS").to_string_lossy().into_owned()] {
            r.state.lock().unwrap().game_path = picked.into();
            let rows = crash_test_mods(&r.state, &r.mods).unwrap();
            assert_eq!(rows[0].path.as_os_str(), r.mods.join(HAT).as_os_str());
        }
    }

    #[test]
    fn crash_recovery_rejects_an_incomplete_walk() {
        let r = Renamed::new();
        let result = walk_mods(&r.state, &r.mods, None, &|step| {
            if step == ListStep::Begins {
                std::fs::rename(&r.mods, r.mods.with_extension("unavailable")).unwrap();
            }
        }, &|| false, true);
        assert!(matches!(result, Err(e) if e.contains("could not be read")));
    }

    #[test]
    fn a_mod_switched_while_the_list_is_read_keeps_its_size_date_and_container() {
        let r = Renamed::new();
        for (x, bytes) in [("utoc", "toc"), ("UCAS", "container")] {
            std::fs::write(r.mods.join(format!("zzListHat_9999999_P.{x}")), bytes).unwrap();
        }
        let row = |l: &[ModEntry]| (l[0].file_size, l[0].modified_date, l[0].utoc_path.clone());
        let before = row(&r.list(|_, _| ()).0.unwrap());
        assert!(before.0 == 9 && before.1 > 0 && before.2 == Some(r.mods.join("zzListHat_9999999_P.utoc")));
        let off = r.mods.join("zzListHat_9999999_P.bak_repak");
        let list = r.list(|step, _| if step == ListStep::Walked { std::fs::rename(r.mods.join(HAT), &off).unwrap() }).0.unwrap();
        assert_eq!((names(&list), row(&list)), (vec![HAT.to_string()], before.clone()));
        std::fs::rename(&off, r.mods.join(HAT)).unwrap();
        // moved away with its container, or that part way
        let set = ["utoc", "UCAS", "pak"].map(|x| r.mods.join(format!("zzListHat_9999999_P.{x}")));
        for n in 1..=2 {
            let away = |p: &PathBuf| p.with_extension(format!("{}-away", p.extension().unwrap().to_string_lossy()));
            let list = r.list(|step, _| if step == ListStep::Walked { set[..n].iter().for_each(|p| std::fs::rename(p, away(p)).unwrap()) }).0.unwrap();
            assert_eq!(row(&list), before, "{n} of its files");
            set[..n].iter().for_each(|p| std::fs::rename(away(p), p).unwrap());
        }
        let list = r.list(|step, _| if step == ListStep::Walked { set.iter().for_each(|p| std::fs::rename(p, p.with_extension("away")).unwrap()) }).0.unwrap();
        assert_eq!(row(&list), before);
        std::fs::write(&off, b"mod").unwrap();
        // a pak without a container too
        std::fs::rename(&off, r.mods.join(HAT)).unwrap();
        let list = r.list(|step, _| if step == ListStep::Walked { std::fs::rename(r.mods.join(HAT), &off).unwrap() }).0.unwrap();
        assert!(list[0].file_size == 3 && list[0].modified_date > 0);
    }

    #[test]
    fn a_list_held_back_by_another_windows_scan_walks_again() {
        let r = Renamed::new();
        let (list, walks) = r.list(|step, n| if (step, n) == (ListStep::Walked, 1) { r.other_window() });
        let list = list.unwrap();
        assert_eq!((walks, list[0].relink_held), (2, false));
        assert_eq!(list[0].relinked_from.as_deref(), Some(r.mods.join("zzListCap_9999999_P.pak").as_path()));
    }

    #[test]
    fn a_list_nothing_or_only_a_mod_change_held_back_walks_once() {
        let r = Renamed::new();
        assert_eq!(r.list(|_, _| ()).1, 1);
        let edit = RefCell::new(None);
        let (list, walks) = r.list(|_, _| *edit.borrow_mut() = crate::xtra_mutation::edit().ok());
        assert_eq!((walks, list.unwrap()[0].relink_held), (1, true));
    }

    #[test]
    fn a_mod_change_before_the_walk_holds_nothing_back() {
        let r = Renamed::new();
        let (list, walks) = r.list(|step, _| if step == ListStep::Begins { drop(crate::xtra_mutation::edit().unwrap()) });
        assert_eq!((walks, list.unwrap()[0].relink_held), (1, false), "over by the time it began");
        // one running as it began: another scan's records (begun before that change) are no reason to walk again
        let (r, edit) = (Renamed::new(), RefCell::new(None));
        let (list, walks) = r.list(|step, _| match step {
            ListStep::Begins => *edit.borrow_mut() = crate::xtra_mutation::edit().ok(),
            _ => r.state.lock().unwrap().mod_fingerprints.clear(),
        });
        assert_eq!((walks, list.unwrap()[0].relink_held), (1, true));
    }

    /// An install's "before" list never holds what the install adds, whenever it starts or ends.
    #[test]
    fn a_mod_change_beside_the_list_leaves_the_first_walk() {
        // running since the first walk
        let (r, edit) = (Renamed::new(), RefCell::new(None));
        let (list, walks) = r.list(|step, n| if (step, n) == (ListStep::Walked, 1) {
            r.other_window();
            *edit.borrow_mut() = crate::xtra_mutation::edit().ok();
            r.add("zzListNew_9999999_P.pak");
        });
        assert_eq!((names(&list.unwrap()), walks), (vec![HAT.to_string()], 1), "running at the check");
        drop(edit);
        // begun and ended before the check, its file already in the records
        let r = Renamed::new();
        let (list, walks) = r.list(|step, n| if (step, n) == (ListStep::Walked, 1) {
            drop(crate::xtra_mutation::edit().unwrap());
            r.add("zzListNew_9999999_P.pak");
            r.other_window();
        });
        assert_eq!((names(&list.unwrap()), walks), (vec![HAT.to_string()], 1), "over before the check");
        // begun right after the check: running through the second walk, or over before its end
        for over in [false, true] {
            let (r, edit) = (Renamed::new(), RefCell::new(None));
            let (list, walks) = r.list(|step, n| match (step, n) {
                (ListStep::Walked, 1) => r.other_window(),
                (ListStep::Again, _) => {
                    *edit.borrow_mut() = crate::xtra_mutation::edit().ok();
                    r.add("zzListNew_9999999_P.pak");
                    if over {
                        edit.borrow_mut().take();
                    }
                }
                _ => {}
            });
            assert_eq!((names(&list.unwrap()), walks), (vec![HAT.to_string()], 2), "after the check, over: {over}");
        }
    }

    /// A list answers for the folder it was asked about.
    #[test]
    fn another_folder_or_none_beside_the_list_leaves_the_first_walk() {
        for (when, walks_wanted) in [(ListStep::Walked, 1), (ListStep::Again, 2)] {
            let r = Renamed::new();
            let other = r.mods.with_file_name("other");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join("zzListOther_9999999_P.pak"), b"x").unwrap();
            let (list, walks) = r.list(|step, n| {
                if (step, n) == (ListStep::Walked, 1) {
                    r.other_window();
                }
                if (step, n) == (when, 1) {
                    r.state.lock().unwrap().game_path = other.clone();
                }
            });
            assert_eq!((names(&list.unwrap()), walks), (vec![HAT.to_string()], walks_wanted));
        }
        // the folder went away between the walks: no error in place of a good list
        let r = Renamed::new();
        let (list, _) = r.list(|step, n| match (step, n) {
            (ListStep::Walked, 1) => r.other_window(),
            (ListStep::Again, _) => std::fs::rename(&r.mods, r.mods.with_file_name("gone")).unwrap(),
            _ => {}
        });
        assert_eq!(names(&list.unwrap()), [HAT]);
    }
}

#[cfg(test)]
mod state_file_tests {
    use super::*;

    /// A state of about 343 KB, as 1,000 mods with tags and a record each make.
    fn large() -> AppState {
        let mut s = AppState { game_path: PathBuf::from(r"C:\Games\Paks\~mods"), ..Default::default() };
        let prints = s.mod_fingerprints.entry("c:/games/paks/~mods".into()).or_default();
        for i in 0..1000 {
            let (key, tags) = (format!("~mods/Skins \u{e9}\u{4e2d} {i}/Some Mod Name {i}_9999999_P"), vec!["Skins".to_string(), format!("Tag {}", i % 40), "\u{1f3ae} \"quoted\"".into()]);
            s.mod_tags.insert(key.clone(), tags.clone());
            s.mod_tags_by_key.insert(key.clone(), tags);
            prints.insert(key.clone(), xtra_fingerprints::Print { path: format!("{key}.pak"), stamp: format!("{i}|1794174760"), from: (i % 9 == 0).then(|| (key.clone(), 1)), ..Default::default() });
            s.mod_tags_migrated.insert(key);
        }
        s
    }

    struct Counted<T>(T, usize);
    impl<T: std::io::Read> std::io::Read for Counted<T> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.1 += 1;
            self.0.read(b)
        }
    }
    impl<T: std::io::Write> std::io::Write for Counted<T> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1 += 1;
            self.0.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }

    #[test]
    fn the_state_goes_out_in_one_write_and_comes_in_whole() {
        let s = large();
        let mut before = Vec::new();
        serde_json::to_writer_pretty(&mut before, &s).unwrap(); // how it was written until now
        assert!(before.len() > 300_000, "{}", before.len());
        let mut out = Counted(Vec::new(), 0);
        write_state(&mut out, &s).unwrap();
        assert_eq!(out.1, 1);
        assert!(out.0 == before, "the same bytes in the same order");
        let mut from = Counted(&before[..], 0);
        let back = read_state(&mut from).unwrap();
        assert!(from.1 < 64, "{} reads", from.1);
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::from_slice::<serde_json::Value>(&before).unwrap());
    }

    #[test]
    fn a_save_and_a_load_give_the_same_json() {
        let d = tempfile::tempdir().unwrap();
        let (s, path) = (large(), d.path().join("repakxtra-state.json"));
        std::fs::write(&path, "the state before").unwrap();
        save_state_in(d.path(), &s).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), serde_json::to_vec_pretty(&s).unwrap());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "swapped in, nothing left beside it, and no .bad copy");
        assert_eq!(serde_json::to_value(load_state_from(&path, d.path()).unwrap()).unwrap(), serde_json::to_value(&s).unwrap());
    }

    #[test]
    fn a_saved_setting_the_app_no_longer_has_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("repakxtra-state.json");
        let now = serde_json::to_value(large()).unwrap();
        let mut old = now.clone();
        for (key, value) in [("view_mode", "grid".into()), ("show_hero_bg", serde_json::Value::Bool(true))] {
            assert!(old.as_object_mut().unwrap().insert(key.into(), value).is_none(), "{key} is still saved");
        }
        std::fs::write(&path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(load_state_from(&path, d.path()).unwrap()).unwrap(), now);
        assert!(!d.path().join("repakxtra-state.json.bad").exists());
    }

    #[test]
    fn a_state_that_cannot_be_read_is_kept_as_bad() {
        let d = tempfile::tempdir().unwrap();
        let own = tempfile::tempdir().unwrap();
        let path = d.path().join("repakxtra-state.json");
        let default = serde_json::to_value(AppState::default()).unwrap();
        let is_default = |s: AppState| serde_json::to_value(s).unwrap() == default;
        assert!(is_default(load_state_from(&path, own.path()).unwrap()), "none yet");
        assert_eq!(std::fs::read_dir(own.path()).unwrap().count(), 0);
        let whole = serde_json::to_vec_pretty(&large()).unwrap();
        let cut = &whole[..whole.len() / 2];
        for bad in [cut, b"", b"{}", &[&whole[..], b"x"].concat()[..], b"\xff\xfe{"] {
            std::fs::write(&path, bad).unwrap();
            assert!(is_default(load_state_from(&path, own.path()).unwrap()));
            assert_eq!(std::fs::read(own.path().join("repakxtra-state.json.bad")).unwrap(), bad, "kept, in the app's own folder");
        }
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }
}

#[cfg(all(test, windows))]
mod held_state_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_state_another_program_holds_is_waited_for_and_never_read_as_defaults() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("repakxtra-state.json");
        let mine = AppState { custom_tag_catalog: vec!["mine".into()], ..Default::default() };
        save_state_in(d.path(), &mine).unwrap();
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let held = hold();
        assert!(load_state_from(&path, d.path()).is_err());
        drop(held);
        let held = hold();
        let freed = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(150)); drop(held) });
        assert_eq!(load_state_from(&path, d.path()).unwrap().custom_tag_catalog, ["mine"]);
        freed.join().unwrap();
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "no .bad copy");
    }
}

#[cfg(test)]
mod extract_source_tests {
    use super::*;

    #[test]
    fn a_mod_that_is_off_is_extracted_like_one_that_is_on() {
        for ending in ["pak", "bak_repak", "pak.bak_repak", "pak_disabled"] {
            let d = tempfile::tempdir().unwrap();
            let main = d.path().join(format!("Skin.v2_99_P.{ending}"));
            std::fs::write(&main, "p").unwrap();
            assert_eq!(extract_from(&main), (main.clone(), "Skin.v2_99_P".to_string()), "{ending}");
            assert!(crate::xtra_bundle::is_main(&main), "{ending}");
            let utoc = d.path().join("Skin.v2_99_P.utoc");
            std::fs::write(&utoc, "t").unwrap();
            assert_eq!(extract_from(&main), (utoc, "Skin.v2_99_P".to_string()), "{ending}");
        }
        assert!(!crate::xtra_bundle::is_main(Path::new("a.txt")));
    }
}

#[cfg(test)]
mod save_settings_tests {
    use super::*;

    #[test]
    fn a_save_that_fails_leaves_every_setting_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let blocked = d.path().join("a file, not a folder");
        std::fs::write(&blocked, "x").unwrap();
        let mut state = AppState::default();
        let json = |s: &AppSettings| serde_json::to_value(s).unwrap();
        let before = app_settings(&state);
        let mut next = before.clone();
        (next.hide_suffix, next.allow_mod_overwrite, next.launcher_type) = (!before.hide_suffix, !before.allow_mod_overwrite, "other".into());
        assert!(change_settings(&mut state, next.clone(), |s| save_state_in(&blocked, s)).is_err());
        assert_eq!(json(&app_settings(&state)), json(&before));
        change_settings(&mut state, next.clone(), |s| save_state_in(d.path(), s)).unwrap();
        assert_eq!(json(&app_settings(&state)), json(&next));
    }
}

#[cfg(test)]
mod install_row_tests {
    use super::*;

    #[test]
    fn two_paks_of_one_name_each_find_their_own_row() {
        let row = |name: &str, variant: Option<&str>| serde_json::from_value::<ModToInstall>(serde_json::json!({
            "path": "a.zip", "mod_name": name, "toRepak": false, "forceLegacy": false, "variant": variant,
        })).unwrap();
        let rows = [row("Skin", None), row("Skin", Some("Red")), row("Skin", Some("Blue"))];
        let find = |variant| row_of(&[0, 1, 2], &rows, "Skin", variant);
        assert_eq!([find(None), find(Some("Red")), find(Some("Blue")), find(Some("Green"))], [Some(0), Some(1), Some(2), None]);
        assert_eq!(row_of(&[1], &rows, "Other", None), Some(1), "one row is the whole archive's");
    }

    fn sent(more: serde_json::Value) -> ModToInstall {
        let mut row = serde_json::json!({ "path": "a.zip", "mod_name": "Skin", "toRepak": false, "forceLegacy": false });
        row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn a_name_or_folder_typed_in_the_install_window_never_leaves_the_mods_folder() {
        for bad in [serde_json::json!({ "customName": "..\\A" }), serde_json::json!({ "installSubfolder": "../Outside" }), serde_json::json!({ "installSubfolder": "/Outside" })] {
            assert!(typed_ok(&[sent(serde_json::json!({})), sent(bad.clone())]).is_err(), "{bad}");
        }
        for good in [serde_json::json!({ "customName": "", "installSubfolder": "" }), serde_json::json!({ "customName": "Mine", "installSubfolder": "Hero/Skins" }), serde_json::json!({ "customName": null }), serde_json::json!({ "customName": "..\\A", "enabled": false })] {
            assert_eq!(typed_ok(&[sent(good.clone())]), Ok(()), "{good}");
        }
    }

    #[test]
    fn an_archive_that_changed_since_the_window_read_it_is_told_apart() {
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join("a.zip");
        std::fs::write(&zip, "one").unwrap();
        let at = std::fs::metadata(&zip).unwrap().modified().unwrap();
        let row = |stamp: Option<String>| sent(serde_json::json!({ "path": zip.to_string_lossy(), "stamp": stamp }));
        let rows = [row(xtra_unpacked::stamp(&zip)), row(None)];
        assert_eq!(changed_archive(&rows), Ok(()));
        std::fs::write(&zip, "two").unwrap();
        std::fs::File::options().write(true).open(&zip).unwrap().set_modified(at).unwrap();
        assert!(changed_archive(&rows).is_err_and(|e| e.starts_with("[changed] ") && e.contains("a.zip")), "same size and time, other bytes");
        std::fs::remove_file(&zip).unwrap();
        assert!(changed_archive(&rows).is_err(), "gone");
        assert_eq!(changed_archive(&rows[1..]), Ok(()), "a loose .pak or a folder has no stamp");
    }

    #[test]
    fn a_replacement_is_one_mod() {
        let mods = |names: &[(&str, Option<&str>)]| names.iter().map(|(n, v)| crate::install_mod::InstallableMod { mod_name: n.to_string(), variant: v.map(String::from), ..Default::default() }).collect::<Vec<_>>();
        let mut one = mods(&[("Skin_P", Some("Red")), ("Skin_P", Some("Blue"))]);
        assert!(one_replacement(&one).is_err(), "two mods of one name in two folders");
        one.truncate(1);
        assert_eq!(one_replacement(&one), Ok(()));
        let two = mods(&[("B_P", None), ("C_P", None), ("B_P", Some("Red"))]);
        assert!(one_replacement(&two).is_err());
        assert_eq!(one_replacement(&[]), Ok(()), "none is said by the caller");
    }
}

#[cfg(test)]
mod rename_mod_files_tests {
    use super::{plan_rename, rename_mod_files, rename_planned, replace_mod_files};

    #[test]
    fn a_rename_moves_every_file_whatever_the_main_files_ending() {
        for (ending, after) in [("pak", "pak"), ("bak_repak", "bak_repak"), ("pak.bak_repak", "bak_repak"), ("pak_disabled", "pak_disabled"), ("PAK", "PAK")] {
            let dir = tempfile::tempdir().unwrap();
            let p = |name: &str| dir.path().join(name);
            let old = p(&format!("Old.v2_99_P.{ending}"));
            for f in [old.clone(), p("Old.v2_99_P.utoc"), p("Old.v2_99_P.ucas")] {
                std::fs::write(&f, f.extension().unwrap().to_string_lossy().as_bytes()).unwrap();
            }
            let names = || {
                let mut n: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
                n.sort();
                n
            };
            let plan = plan_rename(&old, "New");
            assert_eq!((plan.old_stem.as_str(), plan.new_stem.as_str()), ("Old.v2_99_P", "New_99_P"), "{ending}");
            assert_eq!(plan.new_path, p(&format!("New_99_P.{after}")), "{ending}");

            // a file of another mod under one of the new names stops the whole rename
            let before = names();
            for taken in ["New_99_P.ucas", "New_99_P.utoc"] {
                std::fs::write(p(taken), "another mod's").unwrap();
                assert!(rename_planned(&old, &plan.new_path, plan.is_pak_type, false).is_err(), "{ending} {taken}");
                assert_eq!(std::fs::read_to_string(p(taken)).unwrap(), "another mod's");
                std::fs::remove_file(p(taken)).unwrap();
                assert_eq!(names(), before, "{ending} {taken}");
            }

            rename_planned(&old, &plan.new_path, plan.is_pak_type, false).unwrap();
            let mut all = vec![format!("New_99_P.{after}"), "New_99_P.utoc".to_string(), "New_99_P.ucas".to_string()];
            all.sort();
            assert_eq!(names(), all, "{ending}");
        }
        // any other file is renamed alone
        assert!(!plan_rename(std::path::Path::new("C:/Mods/Notes.txt"), "New").is_pak_type);
    }

    #[test]
    fn renaming_a_copy_never_takes_the_files_the_other_copy_needs() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        let all = ["A_99_P.pak", "A_99_P.pak_disabled", "A_99_P.utoc", "A_99_P.ucas"];
        for name in all {
            std::fs::write(p(name), name).unwrap();
        }
        let refused = [
            ("a rename", rename_mod_files(&p("A_99_P.pak_disabled"), &p("B_99_P.pak_disabled")).is_err()),
            ("a replace", replace_mod_files(&p("A_99_P.pak_disabled"), &p("B_99_P.pak_disabled")).is_err()),
            ("a priority", super::rename_priority(&p("A_99_P.pak_disabled"), 5, None).is_err()),
        ];
        assert_eq!(refused.map(|r| r.1), [true; 3], "{refused:?}");
        for name in all {
            assert_eq!(std::fs::read_to_string(p(name)).unwrap(), name, "{name} is untouched");
        }
        // two copies that are a .pak alone share nothing
        std::fs::remove_file(p("A_99_P.utoc")).unwrap();
        std::fs::remove_file(p("A_99_P.ucas")).unwrap();
        rename_mod_files(&p("A_99_P.pak_disabled"), &p("B_99_P.pak_disabled")).unwrap();
        assert!(p("A_99_P.pak").exists() && p("B_99_P.pak_disabled").exists());
    }

    #[test]
    fn an_old_off_mods_containers_follow_it_and_are_replaced_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        let names = || { let mut v: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect(); v.sort(); v };
        let set = |stem: &str| ["bak_repak", "ucas.bak_repak", "utoc.bak_repak"].map(|x| format!("{stem}.{x}"));
        set("Old_99_P").iter().for_each(|f| std::fs::write(p(f), "ours").unwrap());
        rename_mod_files(&p("Old_99_P.bak_repak"), &p("New_99_P.bak_repak")).unwrap();
        assert_eq!(names(), set("New_99_P"));
        // another copy that needs them stops it
        std::fs::write(p("New_99_P.pak_disabled"), "copy").unwrap();
        assert!(rename_mod_files(&p("New_99_P.bak_repak"), &p("Third_99_P.bak_repak")).is_err());
        std::fs::remove_file(p("New_99_P.pak_disabled")).unwrap();
        // a mod that is a .pak alone never takes over the containers of the one it replaces
        std::fs::write(p("Alone_99_P.bak_repak"), "alone").unwrap();
        replace_mod_files(&p("Alone_99_P.bak_repak"), &p("New_99_P.bak_repak")).unwrap();
        assert_eq!(names(), ["New_99_P.bak_repak"]);
    }

    #[test]
    fn a_file_that_takes_a_name_during_a_rename_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        let text = |name: &str| std::fs::read_to_string(p(name)).unwrap_or_default();
        for f in ["a.pak", "a.utoc", "a.ucas"] { std::fs::write(p(f), "ours").unwrap() }
        // the new main name after the check, then the old name while the rest goes back
        let _race = crate::xtra_bundle::tests::Race::on(vec![(p("b.pak"), "came later"), (p("a.utoc"), "came later")]);
        let e = rename_mod_files(&p("a.pak"), &p("b.pak")).unwrap_err().to_string();
        assert_eq!((text("b.pak").as_str(), text("a.utoc").as_str()), ("came later", "came later"));
        assert_eq!((text("a.pak").as_str(), text("a.ucas").as_str(), text("b.utoc").as_str()), ("ours", "ours", "ours"));
        assert!(e.contains("could not be put back") && e.contains("b.utoc"), "{e}");
    }

    #[test]
    fn a_name_too_long_for_any_file_of_the_set_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        let all = ["a_99_P.pak", "a_99_P.utoc", "a_99_P.ucas"];
        for f in all { std::fs::write(p(f), f).unwrap() }
        // 245 fits as a .pak and not once it is switched off, 251 fits as nothing but the .pak
        for (stem, over) in [(246, "1 character"), (251, "6 characters"), (300, "55 characters")] {
            let new = p(&format!("{}_99_P.pak", "n".repeat(stem - 5)));
            for r in [rename_mod_files(&p("a_99_P.pak"), &new), replace_mod_files(&p("a_99_P.pak"), &new)] {
                let e = r.unwrap_err().to_string();
                assert!(e.contains("too long") && e.contains(&format!("{over} shorter")), "{e}");
            }
            assert!(all.iter().all(|f| p(f).exists()) && std::fs::read_dir(dir.path()).unwrap().count() == 3);
        }
        let fits = p(&format!("{}_99_P.pak", "n".repeat(240)));
        rename_mod_files(&p("a_99_P.pak"), &fits).unwrap();
        crate::xtra_bundle::move_new(&crate::xtra_bundle::companion(&fits, "utoc"), &crate::xtra_bundle::companion(&fits, "utoc")).unwrap();
        assert!(super::toggle_file(&fits, false).is_ok(), "and it still switches off");
    }

    #[test]
    fn a_folder_changes_case_in_one_step() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("banners")).unwrap();
        std::fs::write(dir.path().join("banners").join("a.pak"), "x").unwrap();
        crate::xtra_bundle::move_new(&dir.path().join("banners"), &dir.path().join("BANNERS")).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().file_name(), "BANNERS");
        assert!(dir.path().join("BANNERS").join("a.pak").exists());
    }

    #[test]
    fn a_rename_is_known_to_the_next_list_even_when_the_app_closes_right_after() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("~mods");
        std::fs::create_dir(&mods).unwrap();
        let p = |n: &str| mods.join(n);
        // two copies share size and time, so their stamps alone could never tell which one was renamed
        for f in ["A_99_P.pak", "Copy_99_P.pak", "B_99_P.pak"] { std::fs::write(p(f), if f.starts_with('B') { "other" } else { "x" }).unwrap() }
        let at = std::time::SystemTime::now();
        for f in ["A_99_P.pak", "Copy_99_P.pak"] { std::fs::File::options().write(true).open(p(f)).unwrap().set_modified(at).unwrap() }
        let state = std::sync::Arc::new(std::sync::Mutex::new(super::AppState { game_path: mods.clone(), ..Default::default() }));
        let from = |f: &str| super::list_mods(&state, &|_| (), &|| false).unwrap().into_iter().find(|m| m.path == p(f)).and_then(|m| m.relinked_from);
        assert_eq!(from("A_99_P.pak"), None);
        // onto a name the app knows: the mod there is replaced
        replace_mod_files(&p("A_99_P.pak"), &p("B_99_P.pak")).unwrap();
        crate::xtra_tags::placed(&mut state.lock().unwrap(), &p("A_99_P.pak"), &p("B_99_P.pak"), true);
        assert_eq!(from("B_99_P.pak"), Some(p("A_99_P.pak")));
        // twice before a list: the name the last list had, which the pictures are still under
        for (old, new) in [("Copy_99_P.pak", "C_99_P.pak"), ("C_99_P.pak", "D_99_P.pak")] {
            rename_mod_files(&p(old), &p(new)).unwrap();
            crate::xtra_tags::placed(&mut state.lock().unwrap(), &p(old), &p(new), false);
        }
        assert_eq!(from("D_99_P.pak"), Some(p("Copy_99_P.pak")));
    }

    #[test]
    fn tags_follow_a_rename_whatever_the_main_files_ending() {
        let mods = std::path::PathBuf::from("C:/Mods");
        for ending in ["pak", "bak_repak", "pak_disabled"] {
            let old = mods.join(format!("Old_99_P.{ending}"));
            let new = plan_rename(&old, "New").new_path;
            let mut s = super::AppState { game_path: mods.clone(), ..Default::default() };
            crate::xtra_tags::set(&mut s, &old, vec!["Favorite".into()]);
            assert!(crate::xtra_tags::placed(&mut s, &old, &new, false), "{ending}");
            assert_eq!(crate::xtra_tags::of(&s, &new), ["Favorite"], "{ending}");
            assert!(crate::xtra_tags::of(&s, &old).is_empty(), "{ending}");
        }
    }

    #[test]
    fn a_mod_of_another_install_is_never_updated_into_this_one() {
        use super::subfolder_in;
        use std::path::Path;
        let mods = Path::new("C:/a/~mods");
        assert_eq!(subfolder_in(mods, Path::new("C:/a/~mods/x_9999999_P.pak")).unwrap(), "");
        assert_eq!(subfolder_in(mods, Path::new("C:/a/~mods/KO/Mine/x_9999999_P.pak")).unwrap(), "KO/Mine");
        assert!(subfolder_in(mods, Path::new("C:/b/~mods/x_9999999_P.pak")).is_err());
    }

    #[test]
    fn replace_removes_the_old_mods_side_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        for name in ["a.pak", "b.pak", "b.utoc", "b.ucas"] {
            std::fs::write(p(name), name).unwrap();
        }

        replace_mod_files(&p("a.pak"), &p("b.pak")).unwrap();
        assert_eq!(std::fs::read_to_string(p("b.pak")).unwrap(), "a.pak");
        assert!(!p("a.pak").exists() && !p("b.utoc").exists() && !p("b.ucas").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn replace_never_takes_an_off_copys_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        for name in ["a.pak", "b.bak_repak", "b.utoc", "b.ucas"] {
            std::fs::write(p(name), name).unwrap();
        }

        assert!(replace_mod_files(&p("a.pak"), &p("b.pak")).is_err());
        for name in ["a.pak", "b.bak_repak", "b.utoc", "b.ucas"] {
            assert_eq!(std::fs::read_to_string(p(name)).unwrap(), name, "{name} is untouched");
        }
        assert!(!p("b.pak").exists());
    }

    #[test]
    fn a_mod_an_older_tool_switched_off_never_leaves_its_containers() {
        // X.pak.pak switched off by an older tool: its containers are X.pak.utoc and X.pak.ucas, which the new name would not take along
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        let all = ["X_99_P.pak.bak_repak", "X_99_P.pak.utoc", "X_99_P.pak.ucas"];
        for f in all { std::fs::write(p(f), f).unwrap() }
        for r in [rename_mod_files(&p(all[0]), &p("Y_99_P.pak.bak_repak")), replace_mod_files(&p(all[0]), &p("Y_99_P.pak.bak_repak")), rename_mod_files(&p(all[0]), &p("Sub/X_99_P.pak.bak_repak"))] {
            assert!(r.unwrap_err().contains("Switch it on first"));
        }
        assert!(all.iter().all(|f| p(f).exists()) && std::fs::read_dir(dir.path()).unwrap().count() == 3);
        let on = super::toggle_file(&p(all[0]), false).unwrap();
        rename_mod_files(&on, &p("Y_99_P.pak")).unwrap();
        assert!(["Y_99_P.pak", "Y_99_P.utoc", "Y_99_P.ucas"].iter().all(|f| p(f).exists()));
    }

    #[test]
    fn replace_with_a_change_of_case_keeps_the_mods_own_containers() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        for f in ["Foo_99_P.pak.bak_repak", "Foo_99_P.utoc", "Foo_99_P.ucas"] { std::fs::write(p(f), f).unwrap() }
        replace_mod_files(&p("Foo_99_P.pak.bak_repak"), &p("foo_99_P.bak_repak")).unwrap();
        let mut now: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        now.sort();
        assert_eq!(now, ["foo_99_P.bak_repak", "foo_99_P.ucas", "foo_99_P.utoc"]);
    }

    #[test]
    fn a_name_too_long_for_one_of_its_containers_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let old = format!("{}_99_P", "n".repeat(235));
        // the main file gets shorter (.pak.bak_repak to .bak_repak), its container does not
        let main = dir.path().join(format!("{old}.pak.bak_repak"));
        let part = crate::xtra_bundle::companion(&main, "utoc.bak_repak");
        [&main, &part].iter().for_each(|f| std::fs::write(f, "x").unwrap());
        let new = dir.path().join(format!("{}_99_P.bak_repak", "n".repeat(236)));
        assert!(rename_mod_files(&main, &new).unwrap_err().contains("Make it at least 1 character shorter"));
        assert!(main.exists() && part.exists());
    }

    #[test]
    fn an_old_style_off_name_keeps_its_shared_side_files() {
        // A.pak.bak_repak and A.bak_repak share A.utoc and A.ucas: renaming between them moves only the main file
        for replace in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let p = |name: &str| dir.path().join(name);
            for name in ["A.pak.bak_repak", "A.utoc", "A.ucas"] {
                std::fs::write(p(name), name).unwrap();
            }
            let r = if replace { replace_mod_files(&p("A.pak.bak_repak"), &p("A.bak_repak")) } else { rename_mod_files(&p("A.pak.bak_repak"), &p("A.bak_repak")) };
            r.unwrap();
            assert_eq!(std::fs::read_to_string(p("A.bak_repak")).unwrap(), "A.pak.bak_repak");
            for name in ["A.utoc", "A.ucas"] {
                assert_eq!(std::fs::read_to_string(p(name)).unwrap(), name, "{name} kept (replace: {replace})");
            }
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
        }
    }

    #[test]
    fn failed_replace_restores_the_existing_mod() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        for name in ["b.pak", "b.utoc"] {
            std::fs::write(p(name), name).unwrap();
        }

        // a.pak does not exist, so the rename step fails
        assert!(replace_mod_files(&p("a.pak"), &p("b.pak")).is_err());
        assert_eq!(std::fs::read_to_string(p("b.pak")).unwrap(), "b.pak");
        assert_eq!(std::fs::read_to_string(p("b.utoc")).unwrap(), "b.utoc");
    }

    #[test]
    fn failed_rename_leaves_all_three_files_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let p = |name: &str| dir.path().join(name);
        for name in ["a.pak", "a.utoc", "a.ucas", "b.ucas"] {
            std::fs::write(p(name), name).unwrap();
        }

        assert!(rename_mod_files(&p("a.pak"), &p("b.pak")).is_err());
        for name in ["a.pak", "a.utoc", "a.ucas"] {
            assert!(p(name).exists(), "{name} should be back");
        }
        assert!(!p("b.pak").exists() && !p("b.utoc").exists());
        assert_eq!(std::fs::read_to_string(p("b.ucas")).unwrap(), "b.ucas");

        std::fs::remove_file(p("b.ucas")).unwrap();
        rename_mod_files(&p("a.pak"), &p("b.pak")).unwrap();
        for name in ["b.pak", "b.utoc", "b.ucas"] {
            assert!(p(name).exists(), "{name} should exist");
        }
    }
}

#[tauri::command]
async fn rename_mod(
    mod_path: String,
    new_name: String,
    mode: Option<String>, // repakxtra: "replace" or "keep_both" when the name is taken (xtra_ops::place)
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<String, String> {
    crate::xtra_builtins::fixed_place(Path::new(&mod_path))?; // repakxtra
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let state = state.inner().clone();
    crate::blocking(move || {
    let old_path_buf = PathBuf::from(&mod_path);

    info!(
        "rename_mod called: mod_path={}, new_name={}",
        mod_path, new_name
    );

    if !old_path_buf.exists() {
        let error_msg = format!("File does not exist: {}", mod_path);
        toast_events::emit_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }
    crate::xtra_bundle::typed_name(&new_name).inspect_err(|e| toast_events::emit_rename_failed(&window, e))?;

    let parent = old_path_buf
        .parent()
        .ok_or_else(|| "Cannot get parent directory".to_string())?;
    let RenamePlan { old_stem, new_stem, new_path, is_pak_type } = plan_rename(&old_path_buf, &new_name);
    let new_file_name = new_path.file_name().unwrap_or_default().to_string_lossy().to_string();

    info!(
        "rename_mod: old_stem={}, is_pak_type={}, new_file_name={}",
        old_stem, is_pak_type, new_file_name
    );
    crate::xtra_lock::change(&[&old_path_buf])?; // repakxtra: before a Replace moves the mod there aside
    crate::xtra_bundle::can_move(&old_path_buf, &new_path).inspect_err(|e| toast_events::emit_rename_failed(&window, e))?;
    // repakxtra: a picked Replace (the mod there to Recently deleted) or Keep both ("Name (1)")
    let (new_path, aside) = match mode.as_deref() {
        Some(m) if is_pak_type => { let (p, a) = xtra_ops::place(&new_path, &old_path_buf, Some(m))?; (p, Some(a)) }
        _ => (new_path, None),
    };

    if let Some(a) = &aside {
        if let Err(e) = a.save_tags(&state.lock().unwrap()) {
            return Err(match aside { Some(a) => a.put_back(e), None => e });
        }
    }
    let overwrite = mode.is_none() && is_pak_type && state.lock().unwrap().allow_mod_overwrite; // repakxtra: mode
    if !overwrite && mode.is_none() { // repakxtra: mode
        if let Some(error_msg) = xtra_export::name_taken(parent, &old_stem, &new_stem).map(xtra_ops::collision) { // repakxtra: on, off and .utoc/.ucas names too; the shared dialog
            toast_events::emit_rename_failed(&window, &error_msg);
            return Err(error_msg);
        }
    }
    if !overwrite && new_path.exists() && !is_case_only_rename(&old_path_buf, &new_path) {
        let error_msg = format!("A file with name '{}' already exists", new_file_name);
        let error_msg = match aside { Some(a) => a.put_back(error_msg), None => error_msg }; // repakxtra: nothing took its place
        toast_events::emit_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    let replaced = aside.as_ref().is_some_and(xtra_ops::Aside::replaced) || (overwrite && new_path.exists());
    if let Err(e) = rename_planned(&old_path_buf, &new_path, is_pak_type, overwrite) {
        let e = match aside { Some(a) => a.put_back(e), None => e }; // repakxtra: nothing took its place
        toast_events::emit_rename_failed(&window, &e);
        return Err(e);
    }
    drop(aside); // repakxtra: both mods are where they belong

    // repakxtra: the cached details and tags follow (a rename keeps the files, and the cache checks their times anyway)
    {
        let mut state_guard = state.lock().unwrap();
        move_details(&mut state_guard, &old_path_buf, &new_path);

        if xtra_tags::placed(&mut state_guard, &old_path_buf, &new_path, replaced) { // repakxtra: by folder + name, old map mirrored
            xtra_tags::save(&state_guard);
        }
    }

    info!(
        "rename_mod: successfully renamed {} to {}",
        mod_path,
        new_path.display()
    );

    Ok(new_path.to_string_lossy().to_string())
    }).await
}

#[tauri::command]
async fn create_folder(
    name: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<String, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let state = state.lock().unwrap();
    let game_path = &state.game_path;

    crate::xtra_bundle::typed_folder(&name).inspect_err(|e| toast_events::emit_folder_create_failed(&window, e))?;
    // Create physical directory in ~mods
    let folder_path = game_path.join(&name);

    if folder_path.exists() {
        let error_msg = "Folder already exists".to_string();
        toast_events::emit_folder_create_failed(&window, &error_msg);
        return Err(error_msg);
    }

    // Use create_dir_all to support nested paths like "Category/Subcategory"
    if let Err(e) = std::fs::create_dir_all(&folder_path) {
        let error_msg = format!("Failed to create folder: {}", e);
        toast_events::emit_folder_create_failed(&window, &error_msg);
        return Err(error_msg);
    }

    Ok(name)
}

/// repakxtra: a file, or a link to one, without asking the disk again for each (a folder of thousands is counted at every change).
fn is_file_entry(e: &std::fs::DirEntry) -> bool {
    e.file_type().is_ok_and(|t| t.is_file() || (t.is_symlink() && e.path().is_file()))
}

fn is_mod_name(name: &std::ffi::OsStr) -> bool {
    Path::new(name).extension().and_then(|s| s.to_str()).is_some_and(|ext| matches!(ext, "pak" | "bak_repak" | "pak_disabled"))
}

#[tauri::command]
async fn get_folders(state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<ModFolder>, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
        let game_path = state.lock().unwrap().game_path.clone(); // repakxtra: copied, so the walk never holds up other commands
        folders_of(&game_path)
    }).await
}

/// repakxtra: the mods folder and every folder in it, each with its own mods counted as the walk passes them.
fn folders_of(game_path: &Path) -> Result<Vec<ModFolder>, String> {
    if !game_path.exists() {
        return Ok(Vec::new());
    }

    let mut folders = Vec::new();

    // Get root folder name (e.g., "~mods")
    let root_name = game_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Mods")
        .to_string();

    // Add root folder first (depth 0) - use actual folder name as ID
    folders.push(ModFolder {
        id: root_name.clone(), // Use actual name like "~mods" as ID
        name: root_name.clone(),
        enabled: true,
        expanded: true,
        color: None,
        depth: 0,
        parent_id: None,
        is_root: true,
        mod_count: 0,
    });
    let mut at = vec![0]; // the index in `folders` of the folder open at each depth

    // Recursively scan for subdirectories using WalkDir
    for entry in WalkDir::new(game_path)
        .min_depth(1)
        .into_iter()
        .filter_entry(crate::xtra_bundle::not_staging) // repakxtra: install/receive staging is not a folder
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        let linked = entry.file_type().is_symlink() && path.is_dir();

        if entry.file_type().is_dir() || linked { // repakxtra: the walk knows, no extra disk stat per file
            // Calculate relative path from game_path to get ID
            let relative_path = path
                .strip_prefix(game_path)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| "Unknown".to_string());

            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Unknown")
                .to_string();

            // Calculate depth (number of path segments)
            let depth = relative_path.split('/').count();

            // Calculate parent ID
            let parent_id = if depth > 1 {
                // If depth > 1, parent is the directory containing this one
                // e.g. "A/B" -> parent is "A"
                let parent_rel = std::path::Path::new(&relative_path)
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"));
                parent_rel
            } else {
                // If depth is 1, parent is the root folder
                Some(root_name.clone())
            };

            // the walk never enters a link, so a linked folder is counted here
            let mod_count = if linked {
                std::fs::read_dir(path).into_iter().flatten().flatten().filter(|e| is_mod_name(&e.file_name()) && is_file_entry(e)).count()
            } else {
                0
            };

            at.truncate(entry.depth());
            at.push(folders.len());
            folders.push(ModFolder {
                id: relative_path, // ID is the relative path (e.g. "Category/Subcategory")
                name,
                enabled: true,
                expanded: true,
                color: None,
                depth,
                parent_id,
                is_root: false,
                mod_count,
            });
        } else if is_mod_name(entry.file_name()) && (entry.file_type().is_file() || (entry.file_type().is_symlink() && path.is_file())) {
            folders[at[entry.depth() - 1]].mod_count += 1;
        }
    }

    Ok(folders)
}

#[cfg(test)]
mod folders_of_tests {
    use super::*;

    #[test]
    fn every_folder_counts_its_own_mods_only() {
        let dir = tempfile::tempdir().unwrap();
        let (mods, outside) = (dir.path().join("~mods"), dir.path().join("outside"));
        for f in ["A.pak", "A.utoc", "B.bak_repak", "note.txt", "Heroes/C.pak", "Heroes/Loki/D.pak_disabled", "Heroes/Loki/E.pak", "Heroes/Loki/F.PAK", "Heroes/Z.pak",
            "Empty/x.txt", "Up.pak/G.pak", ".repakxtra-staging/H.pak", "Z.pak"] {
            let p = mods.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        std::fs::create_dir_all(outside.join("deep")).unwrap();
        for f in ["L.pak", "M.pak", "deep/N.pak"] { std::fs::write(outside.join(f), b"x").unwrap() }
        #[cfg(windows)]
        assert!(crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(mods.join("Linked")).arg(&outside).output().unwrap().status.success());
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&outside, mods.join("Linked")).unwrap();

        let mut got: Vec<_> = folders_of(&mods).unwrap().into_iter().map(|f| (f.id, f.mod_count, f.parent_id)).collect();
        assert_eq!(got.remove(0), ("~mods".into(), 3, None), "the root is first");
        got.sort();
        let row = |id: &str, n, parent: &str| (id.to_string(), n, Some(parent.to_string()));
        assert_eq!(got, [row("Empty", 0, "~mods"), row("Heroes", 2, "~mods"), row("Heroes/Loki", 2, "Heroes"), row("Linked", 2, "~mods"), row("Up.pak", 1, "~mods")]);
        assert!(folders_of(&dir.path().join("none")).unwrap().is_empty());
    }
}

/// Get detailed info about the root mods folder
#[tauri::command]
async fn get_root_folder_info(
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<RootFolderInfo, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let game_path = &state.lock().unwrap().game_path.clone(); // repakxtra: copied, so the walk never holds up other commands

    if !game_path.exists() {
        return Err("Game path does not exist".to_string());
    }

    let root_name = game_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Mods")
        .to_string();

    let mut direct_mod_count = 0;
    let mut subfolder_count = 0;

    for entry in std::fs::read_dir(game_path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();

        if path.is_dir() {
            subfolder_count += 1;
        } else if path.is_file() {
            let ext = path.extension().and_then(|s| s.to_str());
            if ext == Some("pak") || ext == Some("bak_repak") || ext == Some("pak_disabled") {
                direct_mod_count += 1;
            }
        }
    }

    Ok(RootFolderInfo {
        name: root_name,
        path: game_path.to_string_lossy().to_string(),
        direct_mod_count,
        subfolder_count,
    })
    }).await
}

#[tauri::command]
async fn update_folder(
    _folder: ModFolder,
    _state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
async fn delete_folder(
    id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<xtra_trash::DeletedFolder, String> { // repakxtra: the trash ids of its files, for Undo
    let game_path = state.lock().unwrap().game_path.clone(); // repakxtra: the one picked as it was asked for, also after a wait
    let _one = xtra_trash::ONE_MOVE.lock().await; // repakxtra: never beside a restore
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    // repakxtra: the files move on a blocking worker without the settings, so a big folder never holds up the rest of the app
    crate::blocking(move || {
    let game_path = &game_path;

    let root_name = game_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if id == root_name {
        let error_msg = "Cannot delete the root folder".to_string();
        toast_events::emit_folder_delete_failed(&window, &error_msg);
        return Err(error_msg);
    }

    let folder_path = game_path.join(&id);

    if !folder_path.exists() {
        let error_msg = "Folder does not exist".to_string();
        toast_events::emit_folder_delete_failed(&window, &error_msg);
        return Err(error_msg);
    }

    let canonical_game_path = match game_path.canonicalize() {
        Ok(path) => path,
        Err(e) => {
            let error_msg = format!("Failed to resolve game path: {}", e);
            toast_events::emit_folder_delete_failed(&window, &error_msg);
            return Err(error_msg);
        }
    };

    let canonical_folder_path = match folder_path.canonicalize() {
        Ok(path) => path,
        Err(e) => {
            let error_msg = format!("Failed to resolve folder path: {}", e);
            toast_events::emit_folder_delete_failed(&window, &error_msg);
            return Err(error_msg);
        }
    };

    if !canonical_folder_path.starts_with(&canonical_game_path)
        || canonical_folder_path == canonical_game_path
    {
        let error_msg = "Refusing to delete outside the mods directory".to_string();
        toast_events::emit_folder_delete_failed(&window, &error_msg);
        return Err(error_msg);
    }

    if !canonical_folder_path.is_dir() {
        let error_msg = "Target path is not a folder".to_string();
        toast_events::emit_folder_delete_failed(&window, &error_msg);
        return Err(error_msg);
    }

    match xtra_trash::discard_tree(&folder_path) { // repakxtra: its mods go to Recently deleted (plain path: shown there)
        Ok(done) => Ok(done),
        Err(e) => {
            toast_events::emit_folder_delete_failed(&window, &e); // repakxtra: not for one the shared dialog says
            Err(e)
        }
    }
    }).await
}

#[tauri::command]
async fn rename_folder(
    id: String,
    new_name: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<String, String> {
    let (state, game_path) = (state.inner().clone(), state.lock().unwrap().game_path.clone()); // repakxtra: as delete_folder
    let _one = xtra_trash::ONE_MOVE.lock().await; // repakxtra: never beside a folder delete or a restore
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    crate::blocking(move || {

    // Prevent renaming root folder
    if id == game_path.file_name().and_then(|n| n.to_str()).unwrap_or("") {
        let error_msg = "Cannot rename the root folder".to_string();
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    crate::xtra_bundle::typed_name(&new_name).inspect_err(|e| toast_events::emit_folder_rename_failed(&window, e))?;

    let old_path = game_path.join(&id);
    if !old_path.exists() {
        let error_msg = "Folder does not exist".to_string();
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    // Build new path: replace only the last path segment with new_name
    let new_id = if let Some(parent) = std::path::Path::new(&id).parent() {
        let parent_str = parent.to_string_lossy().replace('\\', "/");
        if parent_str.is_empty() {
            new_name.clone()
        } else {
            format!("{}/{}", parent_str, new_name)
        }
    } else {
        new_name.clone()
    };

    let new_path = game_path.join(&new_id);

    if new_path.exists() && !is_case_only_rename(&old_path, &new_path) {
        let error_msg = format!("A folder named \"{}\" already exists", new_name);
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    crate::xtra_lock::folder(&old_path)?; // repakxtra: every mod in it
    // Rename the physical directory
    if let Err(e) = crate::xtra_bundle::move_new(&old_path, &new_path) {
        let error_msg = format!("Failed to rename folder: {}", e);
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }
    xtra_tags::after_move(&state, &game_path, |s| xtra_tags::folder_moved(s, &id, &new_id)); // repakxtra: its mods' tags follow

    Ok(new_id)
    }).await
}

/// Move a folder under a different parent (or to root).
/// - `id`: existing folder relative path (e.g. "A/B")
/// - `new_parent_id`: target parent's relative path, or None / root_name to
///   place the folder at the top level.
/// The leaf folder name is preserved; the operation is essentially a rename
/// of the full relative path. Cycles (moving a folder into itself or one of
/// its descendants) and name collisions are rejected.
#[tauri::command]
async fn move_folder(
    id: String,
    new_parent_id: Option<String>,
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<String, String> {
    let (state, game_path) = (state.inner().clone(), state.lock().unwrap().game_path.clone()); // repakxtra: as delete_folder
    let _one = xtra_trash::ONE_MOVE.lock().await; // repakxtra: never beside a folder delete or a restore
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    crate::blocking(move || {

    let root_name = game_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();

    if id.is_empty() || id == root_name {
        let error_msg = "Cannot move the root folder".to_string();
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    // Normalize new_parent_id: empty string or root_name == root.
    let parent_rel: Option<String> = match new_parent_id.as_deref() {
        None => None,
        Some(s) if s.is_empty() || s == root_name => None,
        Some(s) => Some(s.replace('\\', "/")),
    };

    let leaf_name = std::path::Path::new(&id)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid folder id".to_string())?
        .to_string();

    let new_id = match &parent_rel {
        Some(p) => format!("{}/{}", p, leaf_name),
        None => leaf_name.clone(),
    };

    if new_id == id {
        return Ok(new_id);
    }

    // Reject moving a folder into itself or its descendants.
    if let Some(p) = &parent_rel {
        let descendant_prefix = format!("{}/", id);
        if p == &id || p.starts_with(&descendant_prefix) {
            let error_msg = "Cannot move a folder into itself or its own descendants".to_string();
            toast_events::emit_folder_rename_failed(&window, &error_msg);
            return Err(error_msg);
        }
    }

    let old_path = game_path.join(&id);
    if !old_path.exists() {
        let error_msg = "Folder does not exist".to_string();
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    if let Some(p) = &parent_rel {
        let parent_path = game_path.join(p);
        if !parent_path.exists() || !parent_path.is_dir() {
            let error_msg = "Target parent folder does not exist".to_string();
            toast_events::emit_folder_rename_failed(&window, &error_msg);
            return Err(error_msg);
        }
    }

    let new_path = game_path.join(&new_id);
    if new_path.exists() {
        let error_msg = format!(
            "A folder named \"{}\" already exists at the target location",
            leaf_name
        );
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }

    crate::xtra_lock::folder(&old_path)?; // repakxtra: every mod in it
    if let Err(e) = std::fs::rename(&old_path, &new_path) {
        let error_msg = format!("Failed to move folder: {}", e);
        toast_events::emit_folder_rename_failed(&window, &error_msg);
        return Err(error_msg);
    }
    xtra_tags::after_move(&state, &game_path, |s| xtra_tags::folder_moved(s, &id, &new_id)); // repakxtra: its mods' tags follow

    Ok(new_id)
    }).await
}

#[tauri::command]
async fn assign_mod_to_folder(
    mod_path: String,
    folder_id: Option<String>,
    mode: Option<String>, // repakxtra: "replace" or "keep_both" when the name is taken there (xtra_ops::place)
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<String, String> { // repakxtra: where it ended up (Keep both gives it a new name)
    crate::xtra_builtins::fixed_place(Path::new(&mod_path))?; // repakxtra
    let _mutation = crate::xtra_mutation::edit()?;
    let (state, game_path, allow_overwrite) = { let s = state.lock().unwrap(); (state.inner().clone(), s.game_path.clone(), s.allow_mod_overwrite) }; // repakxtra: as delete_folder
    let _one = xtra_trash::ONE_MOVE.lock().await; // repakxtra: never beside a folder delete or a restore
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    crate::blocking(move || {
    let game_path = &game_path;
    let source_path = PathBuf::from(&mod_path);

    if !source_path.exists() {
        let error_msg = "Mod file does not exist".to_string();
        toast_events::emit_move_failed(&window, &error_msg);
        return Err(error_msg);
    }

    let filename = source_path.file_name().ok_or("Invalid file name")?;

    let dest_path = if let Some(folder_name) = folder_id {
        // Move to folder
        let folder_path = game_path.join(&folder_name);
        if !folder_path.exists() {
            let error_msg = "Folder does not exist".to_string();
            toast_events::emit_move_failed(&window, &error_msg);
            return Err(error_msg);
        }
        folder_path.join(filename)
    } else {
        // Move back to root ~mods directory
        game_path.join(filename)
    };

    if dest_path == source_path {
        return Ok(mod_path); // repakxtra
    }

    // repakxtra: on Windows a rename replaces the file already there, which would delete a same-named mod in that folder
    // (on or off, and its .utoc/.ucas). Unless Settings allows overwriting
    crate::xtra_lock::change(&[&source_path])?; // repakxtra: before a Replace moves the mod there aside
    crate::xtra_bundle::can_move(&source_path, &dest_path).inspect_err(|e| toast_events::emit_move_failed(&window, e))?;
    let (dest_path, aside) = match mode.as_deref() { // repakxtra
        Some(m) => { let (p, a) = xtra_ops::place(&dest_path, &source_path, Some(m))?; (p, Some(a)) }
        None => (dest_path, None),
    };
    let taken = !xtra_ops::taken(&dest_path, &source_path).is_empty();
    if mode.is_none() && !allow_overwrite && dest_path.parent() != source_path.parent() && taken {
        let error_msg = xtra_ops::collision("A mod with the same file name is already in that folder."); // repakxtra: the shared dialog
        toast_events::emit_move_failed(&window, &error_msg);
        return Err(error_msg);
    }

    let replaced = aside.as_ref().is_some_and(xtra_ops::Aside::replaced) || taken;
    if let Some(a) = &aside {
        let saved = a.save_tags(&state.lock().unwrap());
        if let Err(e) = saved {
            return Err(match aside { Some(a) => a.put_back(e), None => e });
        }
    }
    // Move the mod together with its .utoc and .ucas files (IoStore files)
    let moved = if allow_overwrite && mode.is_none() { // repakxtra: mode
        replace_mod_files(&source_path, &dest_path)
    } else {
        rename_mod_files(&source_path, &dest_path)
    };
    if let Err(e) = moved {
        let e = match aside { Some(a) => a.put_back(e), None => e }; // repakxtra: nothing took its place
        toast_events::emit_move_failed(&window, &e);
        return Err(e);
    }
    drop(aside); // repakxtra: both mods are where they belong
    xtra_tags::after_move(&state, game_path, |s| {
        xtra_tags::placed(s, &source_path, &dest_path, replaced)
    }); // repakxtra: its tags follow (keys hold the folder; Keep both renames)

    Ok(dest_path.to_string_lossy().into_owned())
    }).await
}

#[tauri::command]
async fn add_custom_tag(
    mod_path: String,
    tag: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let mut state = state.lock().unwrap();

    if !state.custom_tag_catalog.contains(&tag) {
        state.custom_tag_catalog.push(tag.clone());
        state.custom_tag_catalog.sort();
    }

    let path = std::path::Path::new(&mod_path);
    let mut tags = xtra_tags::of(&state, path); // repakxtra: by folder + name
    if !tags.contains(&tag) {
        tags.push(tag);
        tags.sort();
        xtra_tags::set(&mut state, path, tags);
    }

    save_state(&state).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn add_tag_to_catalog(
    tag: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let mut state = state.lock().unwrap();

    if state.custom_tag_catalog.contains(&tag) { return Ok(()); }
    state.custom_tag_catalog.push(tag.clone());
    state.custom_tag_catalog.sort();
    if let Err(e) = save_state(&state) {
        state.custom_tag_catalog.retain(|t| *t != tag);
        return Err(e.to_string());
    }
    Ok(())
}

#[tauri::command]
async fn delete_tags_from_all_mods(
    tags: Vec<String>,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<xtra_tags::DeletedTag>, String> {
    let mut state = state.lock().unwrap();

    xtra_tags::delete_everywhere(&mut state, tags, save_state).map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_custom_tag(
    mod_path: String,
    tag: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let mut state = state.lock().unwrap();

    let path = std::path::Path::new(&mod_path);
    let mut tags = xtra_tags::of(&state, path); // repakxtra: by folder + name
    tags.retain(|t| t != &tag);
    xtra_tags::set(&mut state, path, tags);

    save_state(&state).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn get_all_tags(state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<String>, String> {
    let state = state.lock().unwrap();
    let mut tags_vec = state.custom_tag_catalog.clone();
    tags_vec.sort();
    Ok(tags_vec)
}

/// repakxtra: switches one mod file on (.pak) or off (.bak_repak) by renaming it and returns its new path. Never over an
/// on and an off copy side by side unless `allow_overwrite` (a rename on Windows would delete the other copy).
fn toggle_file(path: &Path, allow_overwrite: bool) -> Result<PathBuf, String> {
    let new_path = crate::xtra_bundle::flipped(path);
    // turning it off: the off copy an older tool left counts too, or both would be off
    let off = crate::xtra_bundle::companion(path, "pak.bak_repak");
    let older = path.extension().is_some_and(|x| x == "pak") && off != new_path && off.exists() && crate::xtra_bundle::flipped(&off) == path; // nothing would replace it
    if older || (new_path.exists() && !allow_overwrite) {
        return Err(format!("Both an on and an off copy of {} are in the mods folder. Delete one of them, then switch it.", crate::xtra_bundle::stem_of(path)));
    }
    crate::xtra_lock::change(&[path, &new_path])?; // the last thing before the rename
    std::fs::rename(path, &new_path).map_err(|e| xtra_ops::io(&e).unwrap_or_else(|| format!("Failed to toggle mod: {}", e)))?; // says when the game holds it
    Ok(new_path)
}

#[tauri::command]
async fn toggle_mod(
    mod_path: String,
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
    confirmed_path: Option<bool>,
) -> Result<serde_json::Value, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let (enabled, path) = toggle_one(mod_path, &window, state.inner())?;
    Ok(xtra_toggle::reply(enabled, path, confirmed_path))
}

/// repakxtra: one switch, the mutation gate held by the caller (toggle_mod, xtra_toggle.rs).
pub(crate) fn toggle_one(mod_path: String, window: &Window, state: &Arc<Mutex<AppState>>) -> Result<(bool, PathBuf), String> {
    let path = PathBuf::from(&mod_path);

    if !path.exists() {
        let error_msg = "Mod file does not exist".to_string();
        toast_events::emit_toggle_failed(&window, &error_msg);
        return Err(error_msg);
    }

    // Check current state
    let is_enabled = path.extension().and_then(|s| s.to_str()) == Some("pak");

    // repakxtra: a mod the Mod Updater turned off because it can crash the game stays off (xtra_safe_off.rs)
    if !is_enabled {
        let mods_dir = state.lock().unwrap().game_path.clone();
        if let Some(why) = xtra_safe_off::blocked(&mods_dir, &path) {
            return Err(format!("{}{why}", xtra_safe_off::MARK));
        }
    }

    let allow_overwrite = state.lock().unwrap().allow_mod_overwrite;
    let new_path = match toggle_file(&path, allow_overwrite) {
        Ok(p) => p,
        Err(error_msg) => {
            toast_events::emit_toggle_failed(&window, &error_msg);
            return Err(error_msg);
        }
    };

    // Carry cached details over to the new path (rename keeps the mtime)
    {
        let mut state_guard = state.lock().unwrap();
        if let Some(entry) = state_guard.mod_details_cache.remove(&path) {
            state_guard.mod_details_cache.insert(new_path.clone(), entry);
            xtra_details_cache::mark_dirty(); // repakxtra: the saved copy follows
        }
    }

    xtra_activity::record(if is_enabled { "disable" } else { "enable" }, &[mod_path], &[], ""); // repakxtra: What changed?
    Ok((!is_enabled, new_path))
}

#[derive(Clone, Serialize, Deserialize)]
struct ExternalModMatch {
    path: String,
    enabled: bool,
}

/// Looks for the Project Galacta mod directly inside the base game's `Paks`
/// folder (the parent of `~mods`), for players who dropped it there instead of
/// into the mods folder that `get_pak_files` normally scans.
///
/// Only checks top-level files whose name contains "projectgalacta" before
/// opening anything - the retail game paks that also live in that folder are
/// multi-gigabyte and irrelevant, and the loose "galacta" substring would also
/// catch unrelated hero-specific mods, so the fuller name keeps false matches
/// out. The `WBP_Galacta` asset check on the shortlisted candidate is what
/// actually confirms it.
#[tauri::command]
async fn find_project_galacta_in_paks(
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Option<ExternalModMatch>, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    let game_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    let Some(paks_dir) = game_path.parent().map(|p| p.to_path_buf()) else {
        return Ok(None);
    };

    let Ok(entries) = std::fs::read_dir(&paks_dir) else {
        return Ok(None);
    };

    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str());
        if ext != Some("pak") && ext != Some("bak_repak") && ext != Some("pak_disabled") {
            continue;
        }

        let stem_lower = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if !stem_lower.contains("projectgalacta") || path.is_dir() {
            continue;
        }

        let utoc_path = crate::xtra_bundle::companion(&path, "utoc"); // repakxtra
        // repakxtra: kept by the listing file's size and modified time (xtra_galacta_cache.rs)
        let listed = if utoc_path.exists() { &utoc_path } else { &path };
        let has_galacta_asset = crate::xtra_galacta_cache::has_asset(listed, || {
        let files: Option<Vec<String>> = if utoc_path.exists() {
            use crate::utoc_utils::read_utoc;
            let files: Vec<String> = read_utoc(&utoc_path)
                .iter()
                .map(|e| e.file_path.clone())
                .collect();
            if files.is_empty() {
                None
            } else {
                Some(files)
            }
        } else {
            crate::xtra_details_direct::pak_names(&path).ok()
            .filter(|f| !f.is_empty())
        };

        files.map(|files| files.iter().any(|f| f.to_lowercase().contains("wbp_galacta")))
        });
        let Some(has_galacta_asset) = has_galacta_asset else { continue };

        if has_galacta_asset {
            return Ok(Some(ExternalModMatch {
                path: path.to_string_lossy().to_string(),
                enabled: ext == Some("pak"),
            }));
        }
    }

    Ok(None)
    }).await
}

#[tauri::command]
async fn extract_pak_to_destination(mod_path: String, dest_path: String) -> Result<(), String> {
    crate::blocking(move || {
    let pak_path = PathBuf::from(&mod_path);
    if !pak_path.exists() {
        return Err("Pak file not found".to_string());
    }

    crate::xtra_lock::output(Path::new(&dest_path)).map_err(crate::xtra_lock::plain)?; // repakxtra: never over a library mod the game has
    let dest_dir = PathBuf::from(&dest_path);
    let mod_name = pak_path.file_stem().unwrap().to_string_lossy().to_string();
    let to_create = dest_dir.join(&mod_name);

    std::fs::create_dir_all(&to_create).map_err(|e| e.to_string())?;

    crate::xtra_extract::extract_pak_all(
        pak_path.to_str().unwrap_or_default(),
        to_create.to_str().unwrap_or_default(),
        Some(crate::install_mod::AES_KEY_HEX),
    )
    .map_err(|e| e.to_string())?;

    Ok(())
    }).await
}

/// Extract assets from a mod file (PAK or IoStore) to a destination directory.
/// Automatically detects the mod type and uses the appropriate extraction method.
/// Handles disabled mods (.bak_repak extension) by treating them as PAK files.
///
/// # Arguments
/// * `mod_path` - Path to the mod file (.pak, .utoc, .bak_repak)
/// * `dest_path` - Destination directory for extracted files
///
/// # Returns
/// Number of files extracted
#[tauri::command]
async fn extract_mod_assets(
    mod_path: String,
    dest_path: String,
    window: Window,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<usize, String> {
    crate::xtra_lock::output(Path::new(&dest_path)).map_err(crate::xtra_lock::plain)?; // repakxtra: never over a library mod the game has
    let paks = crate::xtra_ko::paks(&state).ok();
    extract_mod_assets_inner(mod_path, dest_path, window, paks).await
}

/// Where a mod's files are read from (its .utoc when it has one), and the folder name they are extracted to.
fn extract_from(main: &Path) -> (PathBuf, String) {
    // repakxtra: the folder the app opens after (loadoutIdentity.ts modStem)
    if !crate::xtra_bundle::is_main(main) {
        return (main.to_path_buf(), main.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    }
    let utoc = crate::xtra_bundle::companion(main, "utoc"); // repakxtra: keeps dots in the name
    (if utoc.exists() { utoc } else { main.to_path_buf() }, crate::xtra_bundle::stem_of(main))
}

async fn extract_mod_assets_inner(
    mod_path: String,
    dest_path: String,
    window: Window,
    paks: Option<PathBuf>,
) -> Result<usize, String> {
    if !Path::new(&mod_path).exists() {
        return Err(format!("File not found: {}", mod_path));
    }
    // IoStore mods have both .pak (with just chunknames) and .utoc/.ucas (actual data)
    let (path, mod_name) = extract_from(Path::new(&mod_path));
    let output_dir = PathBuf::from(&dest_path).join(&mod_name);

    // Create output directory
    std::fs::create_dir_all(&output_dir).map_err(|e| e.to_string())?;

    // Re-get extension after potential path change
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    match extension.as_str() {
        "utoc" => {
            // IoStore extraction using UAssetTool
            log::info!(
                "Starting IoStore extraction from {:?} to {:?}",
                path,
                output_dir
            );

            // Emit start progress
            let _ = window.emit(
                "extraction_progress",
                ExtractionProgress {
                    current_file: mod_name.clone(),
                    files_extracted: 0,
                    total_files: 0,
                    percentage: 0.0,
                    status: "extracting".to_string(),
                },
            );

            let file_count = crate::xtra_extract::extract_iostore(
                &path.to_string_lossy(),
                &output_dir.to_string_lossy(),
                None, // Use default AES key
                paks.as_deref(),
            )
            .map_err(|e| {
                log::error!("IoStore extraction failed: {}", e);
                let _ = window.emit(
                    "extraction_progress",
                    ExtractionProgress {
                        current_file: mod_name.clone(),
                        files_extracted: 0,
                        total_files: 0,
                        percentage: 0.0,
                        status: "error".to_string(),
                    },
                );
                format!("Failed to extract IoStore: {}", e)
            })?;

            log::info!(
                "Extracted {} files from IoStore to {:?}",
                file_count,
                output_dir
            );

            // No post-extraction .ubulk cleanup. UAssetTool sources a package's bulk data from the
            // container that provided its export data, so a .ubulk is written only when the mod
            // bundle actually contains one — there is no base-game .ubulk left to clean up, and
            // deleting them discarded mip data that mods had shipped.

            // Emit completion progress
            let _ = window.emit(
                "extraction_progress",
                ExtractionProgress {
                    current_file: mod_name.clone(),
                    files_extracted: file_count,
                    total_files: file_count,
                    percentage: 100.0,
                    status: "complete".to_string(),
                },
            );

            Ok(file_count)
        }
        _ if crate::xtra_bundle::is_main(&path) => {
            // PAK extraction, on or off
            let file_list = crate::xtra_details_direct::pak_names(&path).unwrap_or_default();
            let file_count = file_list.len();

            let _ = window.emit(
                "extraction_progress",
                ExtractionProgress {
                    current_file: mod_name.clone(),
                    files_extracted: 0,
                    total_files: file_count,
                    percentage: 0.0,
                    status: "extracting".to_string(),
                },
            );

            // repakxtra: completion counts what was written, not the file list read beforehand
            let extracted = crate::xtra_extract::extract_pak_all(
                path.to_str().unwrap_or_default(),
                output_dir.to_str().unwrap_or_default(),
                Some(crate::install_mod::AES_KEY_HEX),
            )
            .map_err(|e| {
                let _ = window.emit(
                    "extraction_progress",
                    ExtractionProgress {
                        current_file: mod_name.clone(),
                        files_extracted: 0,
                        total_files: file_count,
                        percentage: 0.0,
                        status: "error".to_string(),
                    },
                );
                e.to_string()
            })?;
            let file_count = extracted;

            let _ = window.emit(
                "extraction_progress",
                ExtractionProgress {
                    current_file: mod_name.clone(),
                    files_extracted: file_count,
                    total_files: file_count,
                    percentage: 100.0,
                    status: "complete".to_string(),
                },
            );

            log::info!(
                "Extracted {} files from PAK to {:?}",
                file_count,
                output_dir
            );
            Ok(file_count)
        }
        "ucas" => {
            // User selected .ucas, find the corresponding .utoc
            let utoc_path = path.with_extension("utoc");
            if !utoc_path.exists() {
                return Err(format!("Cannot find .utoc file for: {}", mod_path));
            }

            // Recursively call with the .utoc path
            let utoc_str = utoc_path.to_string_lossy().to_string();
            Box::pin(extract_mod_assets_inner(utoc_str, dest_path, window, paks)).await
        }
        _ => Err(format!(
            "Unsupported file type: .{}. Supported: .pak, .utoc, .ucas, .bak_repak, .pak_disabled",
            extension
        )),
    }
}

#[tauri::command]
async fn check_game_running(state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    let state = state.inner().clone();
    crate::blocking(move || {
    // repakxtra: one process reading answers whether the game runs, since when, and the lock status asked right after
    #[cfg(windows)]
    let seen = if xtra_lock::sandbox_game().is_some() { None } else { xtra_process::started(GAME_EXE) };
    #[cfg(not(windows))]
    let seen: Option<Vec<(u64, u32)>> = None;
    if let Some(s) = &seen { xtra_lock::polled(s) }
    let running = seen.as_ref().map_or_else(is_game_process_running, |s| !s.is_empty());
    crate::xtra_vfx::note_game(running); // repakxtra
    // repakxtra: the mods on as the game starts, and when it ends, so a crash report names only those (xtra_crash.rs).
    // This is the app's game poll (App.tsx, every 5 s)
    static WAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // when the game process itself started: the app opened again during a game is the same launch, and a game that
    // closed and started again between two polls is a new one
    static STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // the start time needs a handle to the game process, which its anti-cheat may refuse: then the launch keeps the time
    // it was first seen, and no relaunch is told from it
    let real = match seen {
        _ if !running => None,
        Some(s) => first_started(s).and_then(|g| g.0),
        None => game_start_info().and_then(|g| g.0),
    };
    // STARTED_REAL: the time in STARTED is the process's own, not when it was first seen (a relaunch compares two real times)
    static STARTED_REAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let before = STARTED.load(std::sync::atomic::Ordering::Relaxed);
    let before_real = STARTED_REAL.load(std::sync::atomic::Ordering::Relaxed);
    let start = if !running { 0 } else { real.unwrap_or(if before != 0 { before } else { now }) };
    let was = WAS.swap(running, std::sync::atomic::Ordering::Relaxed);
    let relaunched = was && running && real.is_some() && before_real && before.abs_diff(start) > 2;
    // a first-seen time is kept for this launch even once the real one can be read: its session was saved under it
    let keep = was && running && !before_real && before != 0;
    let start = if keep { before } else { start };
    STARTED.store(start, std::sync::atomic::Ordering::Relaxed);
    STARTED_REAL.store(running && (if keep { false } else { real.is_some() }), std::sync::atomic::Ordering::Relaxed);
    if running && (!was || relaunched) { xtra_idle::game_started() }
    if was != running || relaunched {
        let mods = state.lock().unwrap().game_path.clone();
        // the end is noted at once: a start still listing the mods folder closes its session if the game ended meanwhile
        static ENDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if !running || relaunched { ENDED.store(now, std::sync::atomic::Ordering::SeqCst); }
        std::thread::spawn(move || {
            if relaunched { xtra_crash::remember_end(start.saturating_sub(1)) } else if !running { xtra_crash::remember_end(now) }
            if running {
                let fresh = xtra_crash::remember_on(&mods, start);
                let ended = ENDED.load(std::sync::atomic::Ordering::SeqCst);
                if ended > start.max(now) { xtra_crash::end_session(start, ended) } // this launch's own session, never a newer one
                xtra_activity::note_versions(&mods, start, fresh)
            }
        });
    }
    if running {
        crate::xtra_previews::stop_kept(false); // repakxtra: a game started outside the app (Steam) gets the kept preview helpers' memory too
    }
    Ok(running)
    }).await
}

/// Reliable game process detection using multiple methods
/// Uses exe() path as primary method, falls back to name() matching
pub(crate) fn is_game_process_running() -> bool {
    if let Some(game) = crate::xtra_lock::sandbox_game() { return game.is_some() } // repakxtra: dev.ps1 -Sandbox, debug builds only
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};

    // repakxtra: on Windows a process name is its exe file name, so names alone answer this. Reading every
    // process's exe, command line, environment and folder (everything()) made each 5 s check far heavier.
    #[cfg(windows)]
    let kind = ProcessRefreshKind::new();
    #[cfg(not(windows))]
    let kind = ProcessRefreshKind::everything();
    let s = System::new_with_specifics(RefreshKind::new().with_processes(kind));

    let game_exe_name = "marvel-win64-shipping.exe";

    for (_pid, process) in s.processes() {
        // Primary method: Check exe() path (most reliable on Windows)
        if let Some(exe_path) = process.exe() {
            if let Some(file_name) = exe_path.file_name() {
                if file_name.to_string_lossy().to_lowercase() == game_exe_name {
                    return true;
                }
            }
        }

        #[cfg(target_os = "linux")]
        for arg in process.cmd() {
            let arg = arg.to_str().unwrap_or("").to_string();
            if arg.to_lowercase().contains(game_exe_name) {
                return true;
            }
        }
        // Fallback: Check process name() directly
        let process_name = process.name().to_string_lossy().to_lowercase();
        if process_name == game_exe_name {
            return true;
        }
    }

    false
}

const GAME_EXE: &str = "marvel-win64-shipping.exe";

// A game with a hidden start time can still be tracked by its process ID.
fn game_start_info() -> Option<(Option<u64>, u32)> {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    first_started(s.processes().values()
        .filter(|p| p.name().to_string_lossy().eq_ignore_ascii_case(GAME_EXE))
        .map(|p| (p.start_time(), p.pid().as_u32())))
}

/// The earliest start that could be read (0 is one that could not), or None when no game runs.
fn first_started(games: impl IntoIterator<Item = (u64, u32)>) -> Option<(Option<u64>, u32)> {
    games.into_iter()
        .min_by_key(|&(time, pid)| (time == 0, time, pid))
        .map(|(time, pid)| ((time > 0).then_some(time), pid))
}

/// Skip the launcher for this start while preserving the player's manual launch settings.
#[tauri::command]
async fn launch_game(app: tauri::AppHandle, state: State<'_, Arc<Mutex<AppState>>>, stretch: Option<[u32; 2]>, unwanted: Option<Vec<String>>) -> Result<(), String> {
    use std::process::Command;
    // repakxtra: a second start can reuse the display guard only after the first
    // command succeeded or rolled back. The delayed record restore runs separately.
    static START: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _start = START.lock().await;
    #[cfg(not(windows))]
    let _ = stretch;
    // Get game path (this is the ~mods folder inside Paks)
    let (mods_path, launcher_type) = {
        let state = state.lock().unwrap();
        (state.game_path.clone(), state.launcher_type.clone())
    };

    #[cfg(windows)]
    let epic_link = if launcher_type == "epic" {
        let link = mods_path.parent().and_then(|paks| xtra_installs::epic_link(&xtra_installs::epic_manifests(), paks));
        Some(link.ok_or("Epic Games has no Marvel Rivals install in the selected folder. Check the game folder and Launcher in Settings.")?)
    } else {
        None
    };

    let checked = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || xtra_builtins::ready_for_launch(&checked, &unwanted.unwrap_or_default())).await.map_err(|e| e.to_string())??;

    crate::xtra_previews::stop_kept(false); // repakxtra: the preview helpers kept warm give their memory to the game
    // repakxtra: selecting the loader is a convenience here, never a reason to refuse Play
    match xtra_project::select(&mods_path) {
        Ok(true) => {
            let _ = app.emit("mods_dir_changed", ());
        }
        Ok(false) => {}
        Err(error) => {
            warn!("Project selection before launch: {error}");
            ui_log::warn("Launch", error);
        }
    }

    // Go up 5 levels to get the actual game root
    // ~mods -> Paks -> Content -> Marvel -> MarvelGame -> MarvelRivals (game root)
    let game_root = mods_path
        .parent() // Paks
        .and_then(|p| p.parent()) // Content
        .and_then(|p| p.parent()) // Marvel
        .and_then(|p| p.parent()) // MarvelGame
        .and_then(|p| p.parent()) // MarvelRivals (game root)
        .ok_or_else(|| "Could not determine game root directory".to_string())?;

    // Path to launch_record file (in the game root, next to MarvelRivals_Launcher.exe)
    let launch_record_path = xtra_launch::record_in(game_root).map_err(|e| e.to_string())?;

    // repakxtra: the screen can take a while to change, so nothing waits on launch_record meanwhile
    #[cfg(windows)]
    let stretch = xtra_stretch::prepare(stretch);
    #[cfg(windows)]
    if let Some(request) = stretch {
        let app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || xtra_stretch::before_launch(app, request)).await;
    }
    let failed = |error: String| {
        #[cfg(windows)]
        if let Some((id, _)) = stretch { xtra_stretch::launch_failed(id); }
        error
    };

    // Backup original value
    let _launch_record = xtra_launch::file_lock(); // repakxtra
    let launch = xtra_launch::skip(&launch_record_path).map_err(|e| failed(format!("Could not set launch_record: {e}")))?;

    // Launch the game via selected launcher (running with parent admin rights)
    #[cfg(target_os = "windows")]
    let launch_result = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        if let Some(link) = &epic_link {
            // not through cmd, which would end the link at its &
            Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(link).spawn()
        } else if launcher_type == "loadingbay" { // repakxtra: Loading Bay has no launch link, the game's own launcher starts it
            let launcher_exe = game_root.join("MarvelRivals_Launcher.exe");
            Command::new("cmd")
                .arg("/C")
                .arg("start")
                .arg("")
                .arg(&launcher_exe)
                .current_dir(&game_root)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        } else {
            Command::new("cmd")
                .arg("/C")
                .arg("start")
                .arg("")
                .arg("steam://run/2767030")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        }
    };

    #[cfg(target_os = "linux")]
    let launch_result = {
        if matches!(launcher_type.as_str(), "epic" | "loadingbay") { // repakxtra: Loading Bay has no launch link, the game's own launcher starts it
            let launcher_exe = game_root.join("MarvelRivals_Launcher.exe");
            Command::new("wine")
                .arg(&launcher_exe)
                .current_dir(&game_root)
                .spawn()
        } else {
            Command::new("xdg-open").arg("steam://run/2767030").spawn()
        }
    };

    // Check launch result
    match launch_result {
        Ok(_) => {
            let launch_id = launch.id;
            info!("Successfully launched Marvel Rivals via Steam");

            // Spawn a background task to restore the launch_record after the game starts
            let launch_record_path_clone = launch_record_path.clone();
            std::thread::spawn(move || {
                use sysinfo::{ProcessRefreshKind, RefreshKind, System};
                // Wait for the game process to start (up to 30 seconds)
                let mut waited = 0;
                let mut game_started = false;

                while waited < 30000 {
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                    waited += 1000;

                    // repakxtra: names first, a full process list each second costs far more
                    #[cfg(windows)]
                    let named = xtra_process::started(GAME_EXE).map(|all| all.into_iter().map(|(_, pid)| sysinfo::Pid::from_u32(pid)).collect::<Vec<_>>());
                    #[cfg(not(windows))]
                    let named: Option<Vec<sysinfo::Pid>> = None;

                    // Check if game process is running
                    let process_refresh = {
                        // On Linux, we need full process info because cmdline is required for detection.
                        // On other platforms, minimal process info is sufficient.
                        #[cfg(target_os = "linux")]
                        {
                            ProcessRefreshKind::everything()
                        }

                        #[cfg(not(target_os = "linux"))]
                        {
                            ProcessRefreshKind::new()
                        }
                    };

                    let mut s = if named.is_some() { System::new() } else {
                        System::new_with_specifics(RefreshKind::new().with_processes(process_refresh))
                    };

                    #[cfg(target_os = "linux")]
                    let found = s.processes().values().any(|p| p.cmd().iter().any(|arg| {
                        xtra_launch::game_argument(&arg.to_string_lossy(), p.environ())
                            .is_some_and(|exe| xtra_launch::started_here(&launch_record_path_clone, &exe))
                    }));
                    #[cfg(not(target_os = "linux"))]
                    let found = {
                        // Only query executable paths for game processes. An inaccessible
                        // path uses the timeout instead of releasing another install early.
                        let ids = named.unwrap_or_else(|| s.processes().values().filter(|p| p.name().to_string_lossy().eq_ignore_ascii_case("marvel-win64-shipping.exe")).map(|p| p.pid()).collect());
                        if !ids.is_empty() {
                            s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&ids), true, ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::Always));
                        }
                        ids.iter().filter_map(|pid| s.process(*pid)?.exe()).any(|exe| xtra_launch::started_here(&launch_record_path_clone, exe))
                    };
                    if found {
                        info!("Game process detected, waiting 2 more seconds before restoring launch_record");
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        game_started = true;
                        break;
                    }
                }

                if !game_started {
                    warn!("Timeout waiting for game to start, restoring launch_record anyway");
                }

                let _launch_record = xtra_launch::file_lock(); // repakxtra
                match xtra_launch::finish(&launch_record_path_clone, launch_id) {
                    Ok(true) => info!("Restored launch_record (game_started: {game_started})"),
                    Ok(false) => {}
                    Err(e) => warn!("Could not restore launch_record: {e}"),
                }
            });

            Ok(())
        }
        Err(e) => {
            error!("Failed to launch game: {}", e);
            if let Err(restore) = xtra_launch::undo_skip(&launch_record_path, launch) {
                return Err(failed(format!("Could not launch the game ({e}) or restore launch_record ({restore}).")));
            }
            Err(failed(format!(
                "Failed to launch game. Please ensure Steam is installed. Error: {}",
                e
            )))
        }
    }
}

/// Toggle the skip launcher patch (manual control)
/// Returns true if skip launcher is now enabled (0), false if disabled (6)
#[tauri::command]
async fn skip_launcher_patch(state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    let _launch_record = xtra_launch::file_lock(); // repakxtra
    // Get game path (this is the ~mods folder inside Paks)
    let mods_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    // Go up 5 levels to get the actual game root
    // ~mods -> Paks -> Content -> Marvel -> MarvelGame -> MarvelRivals (game root)
    let game_root = mods_path
        .parent() // Paks
        .and_then(|p| p.parent()) // Content
        .and_then(|p| p.parent()) // Marvel
        .and_then(|p| p.parent()) // MarvelGame
        .and_then(|p| p.parent()) // MarvelRivals (game root)
        .ok_or_else(|| "Could not determine game root directory".to_string())?;

    // Path to launch_record file
    let launch_record_path = xtra_launch::record_in(game_root).map_err(|e| e.to_string())?;

    info!("Mods path: {:?}", mods_path);
    info!("Game root: {:?}", game_root);
    info!("Launch record path: {:?}", launch_record_path);

    let skip_enabled = xtra_launch::toggle(&launch_record_path).map_err(|e| format!("Could not change launch_record: {e}"))?;
    info!("Skip launcher patch toggled: {}", skip_enabled);

    Ok(skip_enabled)
}

/// Check if skip launcher patch is currently enabled
#[tauri::command]
async fn get_skip_launcher_status(state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    // Get game path (this is the ~mods folder inside Paks)
    let mods_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    // Go up 5 levels to get the actual game root
    // ~mods -> Paks -> Content -> Marvel -> MarvelGame -> MarvelRivals (game root)
    let game_root = mods_path
        .parent() // Paks
        .and_then(|p| p.parent()) // Content
        .and_then(|p| p.parent()) // Marvel
        .and_then(|p| p.parent()) // MarvelGame
        .and_then(|p| p.parent()) // MarvelRivals (game root)
        .ok_or_else(|| "Could not determine game root directory".to_string())?;

    // Path to launch_record file
    let launch_record_path = xtra_launch::record_in(game_root).map_err(|e| e.to_string())?;
    let _launch_record = xtra_launch::file_lock();
    let enabled = xtra_launch::enabled(&launch_record_path).map_err(|e| e.to_string())?;
    ui_log::debug(
        "Tools",
        format!(
            "Skip launcher patch: {}",
            if enabled { "enabled" } else { "disabled" }
        ),
    );
    Ok(enabled)
}

// ============================================================================
// SIG BYPASSER TOGGLE
// ============================================================================

/// Check the status of the Sig Bypasser
/// Returns: "Enabled", "Disabled", or "NotInstalled"
#[tauri::command]
async fn get_sig_bypasser_status(state: State<'_, Arc<Mutex<AppState>>>) -> Result<String, String> {
    let mods_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    let binaries_path = mods_path
        .parent() // Paks
        .and_then(|p| p.parent()) // Content
        .and_then(|p| p.parent()) // Marvel
        .map(|p| p.join("Binaries").join("Win64"))
        .ok_or_else(|| "Could not determine Binaries directory".to_string())?;

    let dsound_path = binaries_path.join("dsound.dll");
    let dsound_disabled_path = binaries_path.join("dsound.dll.disabled");

    // Reported at debug because it is startup noise on a healthy install, but
    // it is the first thing worth knowing when signed mods refuse to load.
    let status = if dsound_path.exists() {
        "Enabled"
    } else if dsound_disabled_path.exists() {
        "Disabled"
    } else {
        "NotInstalled"
    };
    ui_log::debug("Tools", format!("Signature bypass: {}", status));
    Ok(status.to_string())
}

/// Toggle the Sig Bypasser
/// Returns the new status: "Enabled", "Disabled", or "NotInstalled"
#[tauri::command]
async fn toggle_sig_bypasser(state: State<'_, Arc<Mutex<AppState>>>) -> Result<String, String> {
    let mods_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    let binaries_path = mods_path
        .parent() // Paks
        .and_then(|p| p.parent()) // Content
        .and_then(|p| p.parent()) // Marvel
        .map(|p| p.join("Binaries").join("Win64"))
        .ok_or_else(|| "Could not determine Binaries directory".to_string())?;

    let dsound_path = binaries_path.join("dsound.dll");
    let dsound_disabled_path = binaries_path.join("dsound.dll.disabled");
    let _mutation = crate::xtra_mutation::edit()?; // repakxtra
    if crate::xtra_lock::game_open() { // repakxtra: the loader's own files stay put while the game runs
        return Err("Marvel Rivals is running. Close it first.".to_string());
    }

    if dsound_path.exists() {
        // Currently enabled, disable it
        match std::fs::rename(&dsound_path, &dsound_disabled_path) {
            Ok(_) => {
                info!("Disabled Sig Bypasser (renamed to dsound.dll.disabled)");
                Ok("Disabled".to_string())
            }
            Err(e) => Err(format!("Failed to disable Sig Bypasser: {}", e)),
        }
    } else if dsound_disabled_path.exists() {
        // Currently disabled, enable it
        match std::fs::rename(&dsound_disabled_path, &dsound_path) {
            Ok(_) => {
                info!("Enabled Sig Bypasser (renamed back to dsound.dll)");
                Ok("Enabled".to_string())
            }
            Err(e) => Err(format!("Failed to enable Sig Bypasser: {}", e)),
        }
    } else {
        // Not installed
        Err("Sig Bypasser (dsound.dll) is not installed in the Binaries directory.".to_string())
    }
}

/// Result of recompression operation
#[derive(Clone, Serialize, Deserialize)]
struct RecompressResult {
    total_scanned: usize,
    already_oodle: usize,
    recompressed: usize,
    failed: usize,
    skipped_iostore: usize,
    details: Vec<RecompressDetail>,
}

#[derive(Clone, Serialize, Deserialize)]
struct RecompressDetail {
    mod_name: String,
    status: String, // "already_oodle", "recompressed", "failed", "skipped_iostore"
    original_size: u64,
    new_size: Option<u64>,
    error: Option<String>,
}

/// Scan all mods and recompress any that aren't using Oodle compression
#[tauri::command]
async fn recompress_mods(
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<RecompressResult, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // repakxtra: not while Repak X is open (both change the same files)
    let game_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    if !game_path.exists() {
        return Err("Game path does not exist".to_string());
    }
    blocking(move || recompress_mods_now(game_path, window)).await // repakxtra: off the async runtime (holds _mutation)
}

fn recompress_mods_now(game_path: PathBuf, window: Window) -> Result<RecompressResult, String> {
    ui_log::info("Recompress", "Scanning mods for non-Oodle compression...");

    let mut result = RecompressResult {
        total_scanned: 0,
        already_oodle: 0,
        recompressed: 0,
        failed: 0,
        skipped_iostore: 0,
        details: Vec::new(),
    };

    // Collect all .pak files
    let mut pak_files: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(&game_path).into_iter().filter_entry(crate::xtra_bundle::not_staging) /* repakxtra */.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("pak") {
            pak_files.push(path.to_path_buf());
        }
    }

    result.total_scanned = pak_files.len();
    ui_log::debug("Recompress", format!("{} PAK file(s) to check", pak_files.len()));

    // Emit initial progress
    let _ = window.emit(
        "recompress_progress",
        serde_json::json!({
            "current": 0,
            "total": pak_files.len(),
            "status": "Scanning..."
        }),
    );

    for (idx, pak_path) in pak_files.iter().enumerate() {
        let mod_name = pak_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Unknown")
            .to_string();

        // Emit progress
        let _ = window.emit(
            "recompress_progress",
            serde_json::json!({
                "current": idx + 1,
                "total": pak_files.len(),
                "status": format!("Checking: {}", mod_name)
            }),
        );

        // Check if this is an IoStore mod (has .utoc/.ucas files)
        let utoc_path = pak_path.with_extension("utoc");
        let ucas_path = pak_path.with_extension("ucas");

        if utoc_path.exists() && ucas_path.exists() {
            // IoStore mod - check if it needs recompression
            let ucas_size = std::fs::metadata(&ucas_path).map(|m| m.len()).unwrap_or(0);

            // Check if IoStore is already compressed
            let is_compressed =
                match crate::xtra_details_direct::compressed(&utoc_path) {
                    Ok(compressed) => compressed,
                    Err(e) => {
                        warn!(
                            "Failed to check IoStore compression for {}: {}",
                            mod_name, e
                        );
                        result.failed += 1;
                        result.details.push(RecompressDetail {
                            mod_name,
                            status: "failed".to_string(),
                            original_size: ucas_size,
                            new_size: None,
                            error: Some(format!("Failed to check compression: {}", e)),
                        });
                        continue;
                    }
                };

            if is_compressed {
                // Already compressed
                info!("IoStore already compressed: {}", mod_name);
                result.already_oodle += 1;
                result.details.push(RecompressDetail {
                    mod_name,
                    status: "already_oodle".to_string(),
                    original_size: ucas_size,
                    new_size: None,
                    error: None,
                });
            } else {
                // Need to recompress IoStore
                info!("Recompressing IoStore: {}", mod_name);

                let _ = window.emit(
                    "recompress_progress",
                    serde_json::json!({
                        "current": idx + 1,
                        "total": pak_files.len(),
                        "status": format!("Recompressing IoStore: {}", mod_name)
                    }),
                );

                match recompress_iostore_staged(&utoc_path) { // repakxtra: a staged copy, swapped in if the lock says so
                    Ok(_) => {
                        let new_ucas_size =
                            std::fs::metadata(&ucas_path).map(|m| m.len()).unwrap_or(0);
                        info!(
                            "Successfully recompressed IoStore: {} ({} -> {} bytes)",
                            mod_name, ucas_size, new_ucas_size
                        );
                        result.recompressed += 1;
                        result.details.push(RecompressDetail {
                            mod_name,
                            status: "recompressed".to_string(),
                            original_size: ucas_size,
                            new_size: Some(new_ucas_size),
                            error: None,
                        });
                    }
                    Err(e) => {
                        error!("Failed to recompress IoStore {}: {}", mod_name, e);
                        result.failed += 1;
                        result.details.push(RecompressDetail {
                            mod_name,
                            status: "failed".to_string(),
                            original_size: ucas_size,
                            new_size: None,
                            error: Some(format!("Recompression failed: {}", e)),
                        });
                    }
                }
            }
            continue;
        }

        // Try to read the PAK file
        let file = match File::open(pak_path) {
            Ok(f) => f,
            Err(e) => {
                error!("Failed to open PAK file {}: {}", pak_path.display(), e);
                result.failed += 1;
                result.details.push(RecompressDetail {
                    mod_name,
                    status: "failed".to_string(),
                    original_size: 0,
                    new_size: None,
                    error: Some(format!("Failed to open: {}", e)),
                });
                continue;
            }
        };

        let original_size = std::fs::metadata(pak_path).map(|m| m.len()).unwrap_or(0);
        drop(file);

        // For PAK files without IoStore - use uasset_toolkit to extract and recreate with Oodle
        // First check if it already seems Oodle (heuristic: file size relative to content)
        if crate::xtra_native_route::enabled() {
            // packing one again only ever stores its files uncompressed
            result.details.push(RecompressDetail { mod_name, status: "kept_pak".to_string(), original_size, new_size: None, error: None });
            continue;
        }
        info!("Recompressing PAK: {}", mod_name);

        let _ = window.emit(
            "recompress_progress",
            serde_json::json!({
                "current": idx + 1,
                "total": pak_files.len(),
                "status": format!("Recompressing: {}", mod_name)
            }),
        );

        match recompress_pak_file(pak_path) {
            Ok(new_size) => {
                info!(
                    "Successfully recompressed: {} ({} -> {} bytes)",
                    mod_name, original_size, new_size
                );
                result.recompressed += 1;
                result.details.push(RecompressDetail {
                    mod_name,
                    status: "recompressed".to_string(),
                    original_size,
                    new_size: Some(new_size),
                    error: None,
                });
            }
            Err(e) => {
                error!("Failed to recompress {}: {}", mod_name, e);
                result.failed += 1;
                result.details.push(RecompressDetail {
                    mod_name,
                    status: "failed".to_string(),
                    original_size,
                    new_size: None,
                    error: Some(e),
                });
            }
        }
    }

    // Emit completion
    let _ = window.emit(
        "recompress_progress",
        serde_json::json!({
            "current": pak_files.len(),
            "total": pak_files.len(),
            "status": "Complete"
        }),
    );

    let summary = format!(
        "Recompression complete: {} scanned, {} already Oodle, {} recompressed, {} failed",
        result.total_scanned, result.already_oodle, result.recompressed, result.failed
    );
    if result.failed > 0 {
        ui_log::warn("Recompress", summary);
    } else {
        ui_log::success("Recompress", summary);
    }

    Ok(result)
}

/// `from`'s container at `to`, compressed and checked here. False when UAssetTool is to do it, an error when it is off.
fn squeeze_iostore(from: &Path, to: &Path) -> Result<bool, String> {
    let name = from.file_name().unwrap_or_default().to_string_lossy();
    let oodle = crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).map(|_| ()).ok_or_else(|| "Oodle could not be loaded".to_string());
    let done = oodle.and_then(|()| crate::xtra_container_write::squeeze(from, to, &crate::xtra_iostore_read::oodle_compress, &crate::xtra_iostore_read::oodle));
    Ok(crate::xtra_native_route::or_tool(&name, done)?.is_some())
}

/// repakxtra: the tool deletes the .utoc and .ucas before it puts the new ones in, so it works on a copy. The checked copy
/// is then swapped in as one set (its old files are the same mod, so they do not stay in Recently deleted).
fn recompress_iostore_staged(utoc: &Path) -> Result<(), String> {
    crate::xtra_lock::change(&[utoc])?;
    let work = tempfile::Builder::new().prefix(".repakxtra-encrypt-").tempdir_in(utoc.parent().ok_or("No folder")?).map_err(|e| e.to_string())?;
    let copy = work.path().join(utoc.file_name().ok_or("No file name")?);
    let was = crate::xtra_vfx::files_id(utoc);
    if !crate::xtra_native_route::enabled() || !squeeze_iostore(utoc, &copy)? {
        for (from, to) in [(utoc.to_path_buf(), copy.clone()), (crate::xtra_bundle::companion(utoc, "ucas"), crate::xtra_bundle::companion(&copy, "ucas"))] {
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        }
        uasset_toolkit::recompress_iostore(&copy.to_string_lossy()).map_err(|e| e.to_string())?;
        // the tool leaves out a chunk it cannot read and still succeeds: the copy must hold every one, with the same bytes
        let oodle = crate::xtra_container::oodle().ok_or("Oodle is not loaded, so the recompressed copy could not be checked")?;
        crate::xtra_container::same_chunks(utoc, &copy, crate::install_mod::AES_KEY_HEX, &oodle)?;
    }
    let swap = [(copy.clone(), utoc.to_path_buf()), (crate::xtra_bundle::companion(&copy, "ucas"), crate::xtra_bundle::companion(utoc, "ucas"))];
    let owned = [swap[0].1.clone(), swap[1].1.clone()];
    let same = || if was.is_some() && crate::xtra_vfx::files_id(utoc) == was { Ok(()) } else { Err("The mod changed while it was compressed, so it was left as it is. Try again.".into()) };
    if let Some(id) = crate::xtra_bundle::replace_verified(&swap, &owned, &same)? {
        let _ = std::fs::remove_dir_all(xtra_trash::trash_dir().join(id));
    }
    Ok(())
}

/// Recompress a single PAK file by extracting to temp dir and repacking it, with UAssetTool where the app cannot
fn recompress_pak_file(pak_path: &Path) -> Result<u64, String> {
    use tempfile::tempdir;

    crate::xtra_lock::change(&[pak_path])?; // repakxtra: and again right before the swap below
    let temp_dir = tempdir().map_err(|e| format!("Failed to create temp dir: {}", e))?;
    let temp_path = temp_dir.path();

    // Extract PAK to temp dir
    crate::xtra_extract::extract_pak_all(
        pak_path.to_str().unwrap_or_default(),
        temp_path.to_str().unwrap_or_default(),
        Some(crate::install_mod::AES_KEY_HEX),
    )
    .map_err(|e| format!("Failed to extract PAK for recompression: {}", e))?;

    // Collect extracted files
    let mut file_entries: Vec<(String, String)> = Vec::new();
    for entry in WalkDir::new(temp_path).into_iter().filter_map(|e| e.ok()) {
        let p = entry.path();
        if p.is_file() {
            if let (Some(rel), Some(abs)) = (
                p.strip_prefix(temp_path)
                    .ok()
                    .and_then(|r| r.to_str())
                    .map(|s| s.replace('\\', "/")),
                p.to_str().map(|s| s.to_string()),
            ) {
                file_entries.push((rel, abs));
            }
        }
    }

    // repakxtra: beside it under a name the game never loads (swept at the next start), then swapped in if the lock says so
    let part = pak_path.with_extension("pak.part");
    let own = crate::xtra_native_route::enabled() && {
        let files = file_entries.iter().map(|(rel, abs)| std::fs::read(abs).map(|b| (rel.clone(), std::borrow::Cow::Owned(b))).map_err(|e| e.to_string()));
        let name = pak_path.file_name().unwrap_or_default().to_string_lossy();
        crate::xtra_native_route::or_tool(&name, crate::xtra_pak_write::save(&part, "../../../", 0, files))?.is_some()
    };
    let packed = if own { Ok(()) } else {
        uasset_toolkit::create_pak(part.to_str().unwrap_or_default(), file_entries, Some("../../../"), None, Some(crate::install_mod::AES_KEY_HEX))
    };
    packed.map_err(|e| format!("Failed to repack: {}", e))
    .and_then(|_| crate::xtra_lock::change(&[pak_path]))
    .and_then(|()| std::fs::rename(&part, pak_path).map_err(|e| format!("Failed to repack: {}", e)))
    .inspect_err(|_| { let _ = std::fs::remove_file(&part); })?;

    let new_size = std::fs::metadata(pak_path).map(|m| m.len()).unwrap_or(0);
    Ok(new_size)
}

#[tauri::command]
async fn get_app_version() -> Result<String, String> {
    Ok(env!("CARGO_PKG_VERSION").to_string())
}

/// Where the "which version's changelog has been shown" marker lives.
///
/// This deliberately does NOT use localStorage. The webview's storage proved
/// unreliable for at least one user - the changelog reopened on every launch
/// because the marker never survived a restart - while the on-disk config the
/// rest of the app uses persists fine for them. It is also plain text, so a user
/// with no devtools can read and report it.
fn last_seen_version_path() -> PathBuf {
    let app_dir = app_dir(); // repakxtra: its own folder
    let _ = std::fs::create_dir_all(&app_dir);
    // repakxtra: its own marker. Repak X writes its version to last_seen_version.txt in the same folder, so sharing it
    // re-showed What's new on every launch after either app had run
    app_dir.join("repakxtra_last_seen_version.txt")
}

#[tauri::command]
async fn get_last_seen_version() -> Result<String, String> {
    let mut path = last_seen_version_path();
    // repakxtra: before its own marker existed, the shared one held the last version seen
    if !path.exists() { path.set_file_name("last_seen_version.txt") }
    match std::fs::read_to_string(&path) {
        Ok(v) => Ok(v.trim().to_string()),
        // Absent file is the normal first-run case, not an error
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Failed to read {}: {}", path.display(), e)),
    }
}

/// Writes the marker and reads it back, so a silent write failure is reported
/// as a failure rather than silently re-arming the changelog next launch.
#[tauri::command]
async fn set_last_seen_version(version: String) -> Result<bool, String> {
    let path = last_seen_version_path();
    // repakxtra: an older copy (stable after a newer dev or test build) never records or shows its older notes again
    let parse = |v: &str| semver::Version::parse(v.trim().trim_start_matches('v')).ok();
    if let (Some(seen), Some(now)) = (std::fs::read_to_string(&path).ok().and_then(|s| parse(&s)), parse(&version)) {
        if seen > now { return Ok(false) }
    }
    std::fs::write(&path, version.trim())
        .map_err(|e| format!("Failed to write {}: {}", path.display(), e))?;
    let written = std::fs::read_to_string(&path)
        .map_err(|e| format!("Failed to verify {}: {}", path.display(), e))?;
    Ok(written.trim() == version.trim())
}

/// Check for application updates and emit update_available event when found
#[tauri::command]
async fn check_for_updates(window: Window) -> Result<Option<UpdateInfo>, String> {
    // repakxtra: repakxtra's own releases (xtra_update.rs), not upstream Repak X's
    if true {
        if xtra_zip_move::owns_the_check().await { return Ok(None) } // this start is already installing the update
        let info = xtra_update::check().await?;
        if let Some(i) = &info {
            let _ = window.emit("update_available", i);
        }
        return Ok(info);
    }
    ui_log::info("Update", "Checking for a newer Repak-X release...");

    let client = reqwest::Client::new();
    let url = "https://api.github.com/repos/X-zant/Repak-X/releases/latest";

    let res = client
        .get(url)
        .header("User-Agent", "RepakX")
        .send()
        .await
        .map_err(|e| {
            ui_log::warn("Update", format!("Update check failed: {}", e));
            format!("Request failed: {}", e)
        })?;

    if !res.status().is_success() {
        ui_log::warn(
            "Update",
            format!("Update check skipped - GitHub returned {}", res.status()),
        );
        return Ok(None);
    }

    let json: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;

    let tag_name = json["tag_name"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('v');
    let current = env!("CARGO_PKG_VERSION");

    if let (Ok(remote_ver), Ok(current_ver)) = (
        semver::Version::parse(tag_name),
        semver::Version::parse(current),
    ) {
        if remote_ver > current_ver {
            let url = json["html_url"].as_str().unwrap_or("").to_string();
            let assets = json["assets"].as_array();
            let changelog = json["body"].as_str().map(|s| s.to_string());

            let mut asset_url = None;
            let mut asset_name = None;

            // Find the appropriate asset for the current platform using RUNTIME detection
            if let Some(assets) = assets {
                // Runtime OS detection - works correctly even when cross-compiled
                let platform_pattern = if cfg!(target_os = "windows") {
                    "Windows"
                } else if cfg!(target_os = "linux") {
                    "Linux"
                } else if cfg!(target_os = "macos") {
                    "macOS"
                } else {
                    ""
                };

                // First, try to find a platform-specific asset
                if let Some(asset) = assets.iter().find(|a| {
                    let name = a["name"].as_str().unwrap_or("");
                    name.contains(platform_pattern)
                        && (name.ends_with(".zip")
                            || name.ends_with(".tar.gz")
                            || name.ends_with(".exe")
                            || name.ends_with(".msi"))
                }) {
                    asset_url = asset["browser_download_url"]
                        .as_str()
                        .map(|s| s.to_string());
                    asset_name = asset["name"].as_str().map(|s| s.to_string());
                }

                // Fallback: if no platform-specific asset found, try generic patterns based on OS
                if asset_url.is_none() {
                    if cfg!(target_os = "windows") {
                        if let Some(asset) = assets.iter().find(|a| {
                            let name = a["name"].as_str().unwrap_or("");
                            name.ends_with(".zip")
                                || name.ends_with(".exe")
                                || name.ends_with(".msi")
                        }) {
                            asset_url = asset["browser_download_url"]
                                .as_str()
                                .map(|s| s.to_string());
                            asset_name = asset["name"].as_str().map(|s| s.to_string());
                        }
                    } else if cfg!(target_os = "linux") {
                        if let Some(asset) = assets.iter().find(|a| {
                            let name = a["name"].as_str().unwrap_or("");
                            name.ends_with(".tar.gz")
                                || name.ends_with(".AppImage")
                                || name.ends_with(".deb")
                        }) {
                            asset_url = asset["browser_download_url"]
                                .as_str()
                                .map(|s| s.to_string());
                            asset_name = asset["name"].as_str().map(|s| s.to_string());
                        }
                    } else if cfg!(target_os = "macos") {
                        if let Some(asset) = assets.iter().find(|a| {
                            let name = a["name"].as_str().unwrap_or("");
                            name.ends_with(".zip") || name.ends_with(".dmg")
                        }) {
                            asset_url = asset["browser_download_url"]
                                .as_str()
                                .map(|s| s.to_string());
                            asset_name = asset["name"].as_str().map(|s| s.to_string());
                        }
                    }
                }
            }

            let update_info = UpdateInfo {
                latest: tag_name.to_string(),
                url,
                asset_url,
                asset_name,
                changelog,
            };

            // Emit update_available event
            let _ = window.emit("update_available", &update_info);
            ui_log::warn(
                "Update",
                format!("Update available: v{} (running v{})", tag_name, current),
            );

            return Ok(Some(update_info));
        }
    }

    ui_log::success("Update", format!("Repak-X v{} is up to date", current));
    Ok(None)
}

#[derive(Serialize, Deserialize, Clone)]
struct UpdateInfo {
    latest: String,
    url: String,
    asset_url: Option<String>,
    asset_name: Option<String>,
    changelog: Option<String>,
}

/// Progress information for update download
#[derive(Clone, Serialize, Deserialize)]
struct UpdateDownloadProgress {
    /// repakxtra: the page's own number for this download, so it can pass over one it cancelled
    id: Option<u64>,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    percentage: f32,
    status: String, // "downloading", "extracting", "ready", "error"
}

/// Progress information for asset extraction
#[derive(Clone, Serialize, Deserialize)]
struct ExtractionProgress {
    current_file: String,
    files_extracted: usize,
    total_files: usize,
    percentage: f32,
    status: String, // "extracting", "complete", "error"
}

/// Download an update from the given URL
/// Returns the path to the downloaded file
#[tauri::command]
async fn download_update(
    asset_url: String,
    asset_name: String,
    allow_older: Option<bool>,
    id: Option<u64>,
    window: Window,
) -> Result<String, String> {
    xtra_zip_move::idle()?; // repakxtra: the move's installer is in the same folder
    xtra_update::DOWNLOADS.run(fetch_update(asset_url, asset_name, allow_older, id, window)).await
}

pub(crate) async fn fetch_update(
    asset_url: String,
    asset_name: String,
    allow_older: Option<bool>,
    id: Option<u64>,
    window: Window,
) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;

    info!("Starting update download from: {}", asset_url);

    // Both values arrive from the UI: only fetch our own release assets (the name is checked below)
    let prefix = xtra_update::asset_prefix(); // repakxtra: its own releases
    if !asset_url.starts_with(&prefix) {
        return Err(format!("Refusing update from unexpected URL: {}", asset_url));
    }
    // repakxtra: never back to an older version unless asked (the tag in the URL is the release's version)
    let update = xtra_update::asset_version(&asset_url, &prefix).ok_or("The update's release has no version tag")?;
    let current = semver::Version::parse(xtra_update::version()).map_err(|e| e.to_string())?;
    xtra_update::allowed_version(&update, &current, allow_older.unwrap_or(false))?;

    // Create temp directory for the update
    let temp_dir = crate::xtra_updater::update_dir(); // repakxtra: not Repak X's
    // repakxtra: the name comes from the release listing: one plain file name, so the download stays in temp_dir
    // repakxtra: only the release zip, which apply_update checks for the app and edition before installing
    // repakxtra: or an installer, for a release copy only (xtra_update.rs offers it). Its checksum is checked below, and
    // the update script starts it only once the installed folder says it is this edition
    let setup = asset_name.to_ascii_lowercase().ends_with("-setup.exe") && crate::xtra_updater::installs_itself();
    if setup && (asset_name != xtra_edition::setup_name(&update) || asset_url.rsplit('/').next() != Some(asset_name.as_str())) {
        return Err("The installer does not match this edition's release.".into());
    }
    if !crate::xtra_updater::safe_file_name(&asset_name) || !(setup || asset_name.to_ascii_lowercase().ends_with(".zip")) {
        return Err(format!("Unexpected update file name: {asset_name}"));
    }
    crate::xtra_updater::clear_downloads(&temp_dir)?;
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Failed to create temp directory: {}", e))?;

    let download_path = temp_dir.join(&asset_name);

    // Download the file with progress reporting and retry logic
    let client = xtra_update::download_client(); // repakxtra: gives up when GitHub stops answering
    let mut response = None;
    let max_retries = 3;
    for attempt in 1..=max_retries {
        let res = client
            .get(&asset_url)
            .header("User-Agent", "RepakX")
            .send()
            .await;
        match res {
            Ok(r) if r.status().is_success() => {
                response = Some(r);
                break;
            }
            Ok(r) => {
                let status = r.status();
                if attempt < max_retries
                    && (status.as_u16() == 502 || status.as_u16() == 503 || status.as_u16() == 429)
                {
                    info!(
                        "Download attempt {}/{} failed with status {}, retrying...",
                        attempt, max_retries, status
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                } else {
                    return Err(format!("Download failed with status: {}", status));
                }
            }
            Err(e) => {
                if attempt < max_retries {
                    info!(
                        "Download attempt {}/{} failed: {}, retrying...",
                        attempt, max_retries, e
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                } else {
                    return Err(format!("Download request failed: {}", e));
                }
            }
        }
    }
    let response = response.ok_or("Download failed after all retries")?;

    let total_size = response.content_length();
    let mut downloaded: u64 = 0;
    let mut last_emitted_pct: i32 = -1;

    // repakxtra: declared before the file, so the file is closed first
    let partial = xtra_update::Partial::new(&download_path);
    // Create file and stream the download
    let file = tokio::fs::File::create(&download_path)
        .await
        .map_err(|e| format!("Failed to create download file: {}", e))?;
    // repakxtra: batch small network chunks before dispatching disk writes.
    let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, file);

    // Read in small fixed-size pieces (64 KB) for smooth progress updates
    let mut body = response;

    loop {
        let n = body
            .chunk()
            .await
            .map_err(|e| format!("Download stream error: {}", e))?;
        let chunk = match n {
            Some(c) => c,
            None => break,
        };

        // Write the network chunk in 64 KB slices to get granular progress
        let mut offset = 0;
        while offset < chunk.len() {
            let end = (offset + 65_536).min(chunk.len());
            file.write_all(&chunk[offset..end])
                .await
                .map_err(|e| format!("Failed to write chunk: {}", e))?;

            downloaded += (end - offset) as u64;
            offset = end;

            let percentage = if let Some(total) = total_size {
                (downloaded as f32 / total as f32) * 100.0
            } else {
                -1.0
            };

            // Only emit when percentage changes by >= 1% to avoid flooding
            let pct_int = percentage as i32;
            if pct_int > last_emitted_pct {
                last_emitted_pct = pct_int;
                let progress = UpdateDownloadProgress {
                    id,
                    downloaded_bytes: downloaded,
                    total_bytes: total_size,
                    percentage,
                    status: "downloading".to_string(),
                };
                let _ = window.emit("update_download_progress", &progress);
            }
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("Failed to flush file: {}", e))?;
    drop(file);

    // A cut-off download must never be handed to apply_update
    if let Some(total) = total_size {
        if downloaded != total {
            return Err(format!(
                "Update download incomplete: got {} of {} bytes",
                downloaded, total
            ));
        }
    }
    // repakxtra: a corrupted or swapped download never reaches apply_update
    let digest = crate::xtra_update::verify_checksum(&client, &asset_url, &download_path).await?;
    crate::xtra_updater::remember_download(&download_path, digest);
    partial.keep();

    info!("Update downloaded to: {:?}", download_path);

    // Emit completion progress
    let progress = UpdateDownloadProgress {
        id,
        downloaded_bytes: downloaded,
        total_bytes: total_size,
        percentage: 100.0,
        status: "ready".to_string(),
    };
    let _ = window.emit("update_download_progress", &progress);

    // Emit update_downloaded event with the downloaded file path
    let download_result = serde_json::json!({
        "id": id,
        "path": download_path.to_string_lossy().to_string(),
        "size": downloaded,
    });
    let _ = window.emit("update_downloaded", &download_result);
    info!("Emitted update_downloaded event");

    Ok(download_path.to_string_lossy().to_string())
}

/// Apply a downloaded update
/// This creates an updater script and schedules it to run after the app closes
#[tauri::command]
async fn apply_update(downloaded_path: String, window: Window) -> Result<(), String> {
    info!("Applying update from: {}", downloaded_path);
    xtra_zip_move::idle()?; // repakxtra

    // repakxtra: only a file this app downloaded into its own update folder, never any path the page passes
    let download_path = crate::xtra_updater::owned_download(Path::new(&downloaded_path))?;

    // Get the current exe path and directory
    let exe_path =
        std::env::current_exe().map_err(|e| format!("Failed to get current exe path: {}", e))?;
    let app_dir = exe_path.parent().ok_or("Failed to get app directory")?;

    // Get the exe filename for process matching
    let exe_name =
        exe_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(if cfg!(target_os = "windows") {
                "RepakX.exe"
            } else {
                "REPAK-X"
            });

    // Determine archive type
    let is_zip = downloaded_path.to_lowercase().ends_with(".zip");
    let is_tar_gz = downloaded_path.to_lowercase().ends_with(".tar.gz");
    // repakxtra: a download that is not a zip holding an app unpacks to nothing, and the script below would only restart
    // this version (v0.5.0 first shipped a tar named .zip): refused here, while the app is still open to say so
    if is_zip {
        crate::xtra_update::check_update_zip(&download_path)?;
    }

    // Use runtime OS detection to create the appropriate updater script
    if cfg!(target_os = "windows") {
        // repakxtra: a fixed PowerShell script gets every path through environment variables (xtra_updater.rs), so
        // no folder name can change the command, and a failed copy puts the old files back
        if is_zip {
            crate::xtra_updater::launch_zip(&download_path, &crate::xtra_updater::verified(&download_path)?, app_dir, &exe_path, &[])?;
        } else if downloaded_path.to_ascii_lowercase().ends_with("-setup.exe") && crate::xtra_updater::installs_itself() {
            // repakxtra: this edition's installer, run silently over the installed copy (or moving this zip copy there)
            crate::xtra_updater::launch_installer(&download_path, app_dir, &exe_path)?;
        } else {
            return Err(format!("Not an update this app can install: {downloaded_path}"));
        }
        let _ = exe_name;
    } else if cfg!(target_os = "linux") {
        // Linux: Create .sh script
        let linux_script_path = std::env::temp_dir().join("repakxtra_updater.sh"); // repakxtra

        let linux_script = if is_tar_gz {
            format!(
                r#"#!/bin/bash
echo "============================================"
echo "RepakX Portable Update"
echo "============================================"
echo ""
echo "Waiting for RepakX to close..."
sleep 2

# Wait for process to exit
while pgrep -f "{exe_name}" > /dev/null; do
    echo "Still running, waiting..."
    sleep 1
done

echo "RepakX closed. Starting update..."
echo ""

# Extract update
TEMP_DIR="{temp_dir}"
ARCHIVE_PATH="{archive_path}"
APP_DIR="{app_dir}"

echo "Extracting update archive..."
mkdir -p "$TEMP_DIR/extracted"
tar -xzf "$ARCHIVE_PATH" -C "$TEMP_DIR/extracted"

# Check for nested folder
EXTRACTED_DIR="$TEMP_DIR/extracted"
SUBDIR_COUNT=$(find "$EXTRACTED_DIR" -maxdepth 1 -type d | wc -l)
if [ "$SUBDIR_COUNT" -eq 2 ]; then
    SUBDIR=$(find "$EXTRACTED_DIR" -maxdepth 1 -type d ! -path "$EXTRACTED_DIR" | head -1)
    if [ -f "$SUBDIR/REPAK-X" ] || [ -f "$SUBDIR/repak-x" ]; then
        EXTRACTED_DIR="$SUBDIR"
    fi
fi

echo "Source: $EXTRACTED_DIR"
echo "Destination: $APP_DIR"
echo ""

echo "Copying new files..."
cp -rf "$EXTRACTED_DIR"/* "$APP_DIR/"
chmod +x "$APP_DIR/REPAK-X" 2>/dev/null || chmod +x "$APP_DIR/repak-x" 2>/dev/null || true

# Flattening migration guard: the new layout places UAssetTool.dll at the root and removes the
# uassettool folder. Remove the old uassettool folder ONLY when the incoming
# release ships the exact marker (UAssetTool.dll) at the root AND no longer ships the folder.
# Hardcode the marker name -- NEVER match *.dll, because Oodle DLLs also live in this folder and a
# wildcard would falsely "detect AOT" and delete a still-needed UAssetTool binary.
if [ -f "$EXTRACTED_DIR/UAssetTool.dll" ] && [ ! -d "$EXTRACTED_DIR/uassettool" ]; then
    rm -rf "$APP_DIR/uassettool" 2>/dev/null
fi
# Always-wrong locations (never the resolved tool path) -- safe to clean unconditionally
rm -f "$APP_DIR/UAssetTool" "$APP_DIR/tools/UAssetTool" "$APP_DIR/tools/uassettool/UAssetTool" 2>/dev/null

echo "Cleaning up..."
rm -rf "$TEMP_DIR"

echo ""
echo "============================================"
echo "Update complete!"
echo "============================================"
echo ""
echo "Launching RepakX..."
sleep 2
"{exe_path}" &

# Delete this script
rm -f "$0"
"#,
                exe_name = exe_name,
                temp_dir = download_path
                    .parent()
                    .unwrap_or(&std::env::temp_dir())
                    .to_string_lossy(),
                archive_path = download_path.to_string_lossy(),
                app_dir = app_dir.to_string_lossy(),
                exe_path = exe_path.to_string_lossy(),
            )
        } else if is_zip {
            format!(
                r#"#!/bin/bash
echo "============================================"
echo "RepakX Portable Update"
echo "============================================"
echo ""
echo "Waiting for RepakX to close..."
sleep 2

# Wait for process to exit
while pgrep -f "{exe_name}" > /dev/null; do
    echo "Still running, waiting..."
    sleep 1
done

echo "RepakX closed. Starting update..."
echo ""

# Extract update
TEMP_DIR="{temp_dir}"
ZIP_PATH="{zip_path}"
APP_DIR="{app_dir}"

echo "Extracting update archive..."
mkdir -p "$TEMP_DIR/extracted"
unzip -o "$ZIP_PATH" -d "$TEMP_DIR/extracted"

# Check for nested folder
EXTRACTED_DIR="$TEMP_DIR/extracted"
SUBDIR_COUNT=$(find "$EXTRACTED_DIR" -maxdepth 1 -type d | wc -l)
if [ "$SUBDIR_COUNT" -eq 2 ]; then
    SUBDIR=$(find "$EXTRACTED_DIR" -maxdepth 1 -type d ! -path "$EXTRACTED_DIR" | head -1)
    if [ -f "$SUBDIR/REPAK-X" ] || [ -f "$SUBDIR/repak-x" ]; then
        EXTRACTED_DIR="$SUBDIR"
    fi
fi

echo "Source: $EXTRACTED_DIR"
echo "Destination: $APP_DIR"
echo ""

echo "Copying new files..."
cp -rf "$EXTRACTED_DIR"/* "$APP_DIR/"
chmod +x "$APP_DIR/REPAK-X" 2>/dev/null || chmod +x "$APP_DIR/repak-x" 2>/dev/null || true

# Flattening migration guard: the new layout places UAssetTool.dll at the root and removes the
# uassettool folder. Remove the old uassettool folder ONLY when the incoming
# release ships the exact marker (UAssetTool.dll) at the root AND no longer ships the folder.
# Hardcode the marker name -- NEVER match *.dll, because Oodle DLLs also live in this folder and a
# wildcard would falsely "detect AOT" and delete a still-needed UAssetTool binary.
if [ -f "$EXTRACTED_DIR/UAssetTool.dll" ] && [ ! -d "$EXTRACTED_DIR/uassettool" ]; then
    rm -rf "$APP_DIR/uassettool" 2>/dev/null
fi
# Always-wrong locations (never the resolved tool path) -- safe to clean unconditionally
rm -f "$APP_DIR/UAssetTool" "$APP_DIR/tools/UAssetTool" "$APP_DIR/tools/uassettool/UAssetTool" 2>/dev/null

echo "Cleaning up..."
rm -rf "$TEMP_DIR"

echo ""
echo "============================================"
echo "Update complete!"
echo "============================================"
echo ""
echo "Launching RepakX..."
sleep 2
"{exe_path}" &

# Delete this script
rm -f "$0"
"#,
                exe_name = exe_name,
                temp_dir = download_path
                    .parent()
                    .unwrap_or(&std::env::temp_dir())
                    .to_string_lossy(),
                zip_path = download_path.to_string_lossy(),
                app_dir = app_dir.to_string_lossy(),
                exe_path = exe_path.to_string_lossy(),
            )
        } else {
            // For AppImage or other executables
            format!(
                r#"#!/bin/bash
echo "Waiting for RepakX to close..."
sleep 2

while pgrep -f "{exe_name}" > /dev/null; do
    sleep 1
done

echo "Installing update..."
chmod +x "{installer_path}"
"{installer_path}"

rm -f "{installer_path}"
rm -f "$0"
"#,
                exe_name = exe_name,
                installer_path = download_path.to_string_lossy(),
            )
        };

        std::fs::write(&linux_script_path, &linux_script)
            .map_err(|e| format!("Failed to write Linux updater script: {}", e))?;

        info!("Created Linux updater script at: {:?}", linux_script_path);

        // Make script executable and launch it
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&linux_script_path)
                .map_err(|e| format!("Failed to get script metadata: {}", e))?
                .permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&linux_script_path, perms)
                .map_err(|e| format!("Failed to set script permissions: {}", e))?;

            std::process::Command::new("bash")
                .arg(&linux_script_path)
                .spawn()
                .map_err(|e| format!("Failed to launch updater: {}", e))?;
        }

        #[cfg(not(unix))]
        {
            return Err("Linux update not supported on this build".to_string());
        }
    } else {
        return Err("Unsupported operating system for auto-update".to_string());
    }

    info!("Updater script launched, app will update on close");

    // Emit event to notify frontend that update is ready
    let _ = window.emit("update_ready_to_apply", ());

    // Exit immediately so the updater script can continue without manual user action
    info!("Auto-closing app to continue update process");
    window.app_handle().exit(0);

    Ok(())
}

/// Get auto-update preference from settings
#[tauri::command]
async fn get_auto_update_enabled(state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    let state = state.lock().unwrap();
    Ok(state.auto_check_updates)
}

/// Set auto-update preference
#[tauri::command]
async fn set_auto_update_enabled(
    enabled: bool,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let mut state = state.lock().unwrap();
    state.auto_check_updates = enabled;
    save_state(&state).map_err(|e| e.to_string())?;
    Ok(())
}

/// Cancel an ongoing update download (cleanup temp files)
#[tauri::command]
async fn cancel_update_download() -> Result<(), String> {
    xtra_zip_move::idle()?; // its download is the move's installer
    let _ended = xtra_update::DOWNLOADS.stop().await;
    crate::xtra_updater::clear_downloads(&crate::xtra_updater::update_dir())
}

// ============================================================================
// DISCORD RICH PRESENCE COMMANDS
// ============================================================================

/// Enable Discord Rich Presence
#[tauri::command]
async fn discord_connect(discord_state: State<'_, DiscordState>) -> Result<(), String> {
    discord_state.manager.connect()
}

/// Disable Discord Rich Presence
#[tauri::command]
async fn discord_disconnect(discord_state: State<'_, DiscordState>) -> Result<(), String> {
    discord_state.manager.disconnect()
}

/// Check if Discord is connected
#[tauri::command]
async fn discord_is_connected(discord_state: State<'_, DiscordState>) -> Result<bool, String> {
    Ok(discord_state.manager.is_connected())
}

/// repakxtra: the profile's one line, written by custom/discordStatus.ts
#[tauri::command]
async fn discord_set_status(line: String, discord_state: State<'_, DiscordState>) -> Result<(), String> {
    if discord_state.manager.is_connected() {
        discord_state.manager.set_activity(&line)
    } else {
        Ok(())
    }
}

/// Clear Discord activity
#[tauri::command]
async fn discord_clear_activity(discord_state: State<'_, DiscordState>) -> Result<(), String> {
    discord_state.manager.clear_activity()
}

/// Set Discord theme (changes the logo based on app color palette)
/// Theme names: "blue", "red", "green", "purple", "orange", "pink", "cyan", "yellow", "teal", "default"
#[tauri::command]
async fn discord_set_theme(
    theme: String,
    discord_state: State<'_, DiscordState>,
) -> Result<(), String> {
    let resolved_theme = resolve_accent_name(&theme);
    discord_state.manager.set_theme(&resolved_theme);
    Ok(())
}

/// Get current Discord theme
#[tauri::command]
async fn discord_get_theme(discord_state: State<'_, DiscordState>) -> Result<String, String> {
    Ok(discord_state.manager.get_theme())
}

// ============================================================================
// CRASH MONITORING COMMANDS
// ============================================================================

/// Monitor game state and detect crashes
/// This should be called periodically (every 2-5 seconds) from the frontend
#[tauri::command]
async fn monitor_game_for_crashes(
    crash_state: State<'_, CrashMonitorState>,
    window: Window,
) -> Result<Option<crash_monitor::CrashInfo>, String> {
    // Use the shared reliable game detection function
    let game_running = is_game_process_running();

    let mut game_start_time = crash_state.game_start_time.lock().unwrap();
    let mut last_checked = crash_state.last_checked_crash.lock().unwrap();

    // Game just started - record the start time
    if game_running && game_start_time.is_none() {
        let now = std::time::SystemTime::now();
        *game_start_time = Some(now);
        *last_checked = Some(now);
        ui_log::info("Game", "Marvel Rivals started - watching for crashes");
        return Ok(None);
    }

    // Game just stopped - check for crashes that occurred during THIS session
    if !game_running && game_start_time.is_some() {
        let session_start = game_start_time.unwrap();
        let played_secs = session_start.elapsed().map(|d| d.as_secs()).unwrap_or(0);
        ui_log::info(
            "Game",
            format!(
                "Marvel Rivals closed after {}m {}s - checking for crashes...",
                played_secs / 60,
                played_secs % 60
            ),
        );

        // Check for crashes created AFTER the game started
        let new_crashes = crash_monitor::check_for_new_crashes(session_start);

        // Reset state for next session
        *game_start_time = None;

        if !new_crashes.is_empty() {
            ui_log::error(
                "Game",
                format!(
                    "Marvel Rivals crashed - {} crash report(s) from this session",
                    new_crashes.len()
                ),
            );

            // Parse the most recent crash
            if let Some(crash_folder) = new_crashes.first() {
                let crash_info = crash_monitor::parse_crash_info(crash_folder, Vec::new());

                if let Some(ref info) = crash_info {
                    let unknown_error = "Unknown error".to_string();
                    let error_msg = info.error_message.as_ref().unwrap_or(&unknown_error);

                    // These lines are the whole point of the drawer for a
                    // crash: they are what a user is asked to paste when they
                    // report one, and digging them out of repakx.log was the
                    // step that never happened.
                    ui_log::error(
                        "Crash",
                        format!(
                            "Type: {}",
                            info.crash_type.as_deref().unwrap_or("Unknown")
                        ),
                    );

                    // Parse and display detailed error information
                    let (asset_path, error_type, details) =
                        crash_monitor::parse_error_details(error_msg);

                    if let Some(err_type) = error_type {
                        ui_log::error("Crash", format!("Error: {}", err_type));
                    }

                    if let Some(asset) = asset_path {
                        ui_log::error("Crash", format!("Asset: {}", asset));

                        // Extract character ID if present
                        if let Some(char_id) = crash_monitor::extract_character_id(error_msg) {
                            let name = character_data::get_character_name_from_id(&char_id)
                                .unwrap_or_else(|| "unknown hero".to_string());
                            ui_log::error(
                                "Crash",
                                format!("Character: {} ({})", name, char_id),
                            );
                        }
                    }

                    if let Some(detail) = details {
                        ui_log::error("Crash", format!("Details: {}", detail));
                    }

                    // Check if it's a mesh-related crash
                    if crash_monitor::is_mesh_related_crash(error_msg) {
                        ui_log::error(
                            "Crash",
                            "Mesh loading error - a mod's mesh is incompatible with the current game build",
                        );
                    }

                    if let Some(seconds) = info.seconds_since_start {
                        ui_log::debug(
                            "Crash",
                            format!("Time in game: {}m {}s", seconds / 60, seconds % 60),
                        );
                    }

                    ui_log::debug("Crash", format!("Crash folder: {}", crash_folder.display()));
                    ui_log::error(
                        "Crash",
                        format!("{} mod(s) were enabled", info.enabled_mods.len()),
                    );

                    for mod_name in &info.enabled_mods {
                        ui_log::debug("Crash", format!("  enabled: {}", mod_name));
                    }

                    ui_log::debug("Crash", format!("Full error: {}", error_msg));

                    // Update last checked time to avoid re-reporting this crash
                    *last_checked = Some(info.timestamp);

                    // Emit toast notification with crash details
                    toast_events::emit_crash_from_info(&window, info);
                }

                return Ok(crash_info);
            }
        } else {
            ui_log::success("Game", "Game closed normally - no crashes this session");
        }
    }

    Ok(None)
}

/// Check for crashes that occurred in previous sessions (when app wasn't running)
/// This should be called once on app startup to detect crashes from the last game session
#[tauri::command]
async fn check_for_previous_crash(
    state: State<'_, Arc<Mutex<AppState>>>,
    window: Window,
) -> Result<Option<crash_monitor::CrashInfo>, String> {
    // repakxtra: App's game poll calls this every 5 s while the game is closed: one call at a time, so two never
    // report the same new folder
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (last_known, known_at) = {
        let state_guard = state.lock().unwrap();
        (state_guard.last_known_crash_folder.clone(), state_guard.last_known_crash_created)
    };

    // repakxtra: one listing per call, which folder is news in xtra_crash.rs crash_news. An older crash, or a fresh
    // folder whose report is not written yet, is not read (no warning in the log every 5 s)
    let newest = crash_monitor::get_newest_crash_folder();
    let created = newest.as_ref()
        .and_then(|(_, p)| std::fs::metadata(p).and_then(|m| m.created()).ok())
        .and_then(|c| c.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let (fresh, older, known_at) = xtra_crash::crash_news(last_known.as_deref(), known_at, newest.as_ref().map(|(n, _)| n.as_str()), created, now);
    let unwritten = newest.as_ref().is_some_and(|(_, p)| !p.join("CrashContext.runtime-xml").exists());

    // Check for crashes since last known
    let crash_info = if older || (fresh && unwritten) { None } else { crash_monitor::check_for_previous_session_crash(last_known.as_deref(), newest.clone()) };

    if let Some(ref info) = crash_info {
        ui_log::error("Crash", "Marvel Rivals crashed"); // repakxtra: also a crash found while the app runs
        ui_log::debug(
            "Crash",
            format!("Crash folder: {}", info.crash_folder.display()),
        );

        if let Some(ref err_msg) = info.error_message {
            ui_log::error("Crash", err_msg.clone());
        }

        // Emit toast notification
        toast_events::emit_crash_from_info(&window, info);
    } // repakxtra: no "no crashes" line, this runs every 5 s

    // repakxtra: what to save (xtra_crash.rs crash_save). How long this check has watched a fresh folder with no report
    static WATCHED: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);
    let watched = (fresh && !older && crash_info.is_none()).then(|| {
        let mut w = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        let name = newest.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
        match &*w {
            Some((n, since)) if *n == name => Some(since.elapsed().as_secs()),
            _ => { *w = Some((name, std::time::Instant::now())); None }
        }
    }).flatten();
    match (xtra_crash::crash_save(fresh, older, crash_info.is_some(), watched, known_at, created, now), newest) {
        (xtra_crash::CrashSave::Known(time), Some((name, _))) => {
            let mut state_guard = state.lock().unwrap();
            state_guard.last_known_crash_folder = Some(name);
            state_guard.last_known_crash_created = time;
            let _ = save_state(&state_guard);
        }
        (xtra_crash::CrashSave::Time(time), _) => {
            let mut state_guard = state.lock().unwrap();
            state_guard.last_known_crash_created = Some(time);
            let _ = save_state(&state_guard);
        }
        _ => {}
    }

    Ok(crash_info)
}

#[tauri::command]
async fn get_crash_history() -> Result<Vec<PathBuf>, String> {
    let crash_dir = crash_monitor::get_crash_log_path();

    if !crash_dir.exists() {
        return Ok(Vec::new());
    }

    let mut crashes = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&crash_dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                crashes.push(path);
            }
        }
    }

    // Sort by creation time (newest first)
    crashes.sort_by(|a, b| {
        let a_time = std::fs::metadata(a).and_then(|m| m.created()).ok();
        let b_time = std::fs::metadata(b).and_then(|m| m.created()).ok();
        b_time.cmp(&a_time)
    });

    Ok(crashes)
}

#[tauri::command]
async fn get_total_crashes() -> Result<usize, String> {
    Ok(crash_monitor::count_total_crashes())
}

#[tauri::command]
async fn clear_crash_logs() -> Result<usize, String> {
    crash_monitor::clear_all_crashes()
}

#[tauri::command]
async fn dismiss_crash_dialog() -> Result<(), String> {
    // This is a no-op in Tauri version - frontend handles dialog state
    Ok(())
}

#[tauri::command]
async fn get_crash_log_path() -> Result<String, String> {
    Ok(crash_monitor::get_crash_log_path()
        .to_string_lossy()
        .to_string())
}

// ============================================================================
// CHARACTER DATA COMMANDS
// ============================================================================

#[tauri::command]
async fn get_character_data() -> Result<Vec<character_data::CharacterSkin>, String> {
    Ok(character_data::get_all_character_data())
}

#[tauri::command]
async fn get_character_by_skin_id(
    skin_id: String,
) -> Result<Option<character_data::CharacterSkin>, String> {
    Ok(character_data::get_character_by_skin_id(&skin_id))
}

#[tauri::command]
async fn refresh_character_cache() -> Result<String, String> {
    info!("Manually refreshing character data cache...");
    character_data::refresh_cache();
    info!("Character data cache refreshed successfully");
    Ok("Character data cache refreshed successfully".to_string())
}

/// Update character data from GitHub MarvelRivalsCharacterIDs with progress events
/// Supports cancellation via cancel_character_update command
#[tauri::command]
async fn update_character_data_from_github(window: Window) -> Result<usize, String> {
    ui_log::info("CharDB", "Manual update requested - fetching from GitHub...");

    let on_progress = move |msg: &str| {
        // Step-by-step chatter is debug: useful when a fetch stalls, noise when
        // it does not. The drawer's level filter decides which it is.
        ui_log::debug("CharDB", msg);
    };

    match character_data::update_from_github_with_progress(on_progress).await {
        Ok(new_count) => {
            ui_log::success(
                "CharDB",
                format!(
                    "Character database updated: {} new skin(s) ({} total)",
                    new_count,
                    character_data::get_all_character_data().len()
                ),
            );
            // Trigger mod list refresh so new character names show up
            let _ = window.emit("character_data_updated", new_count);
            Ok(new_count)
        }
        Err(e) if e == "Cancelled" => {
            ui_log::warn("CharDB", "Character database update cancelled");
            Err(e)
        }
        Err(e) => {
            ui_log::error("CharDB", format!("Character database update failed: {}", e));
            Err(e)
        }
    }
}

/// Cancel an ongoing character data update
#[tauri::command]
async fn cancel_character_update() -> Result<(), String> {
    character_data::request_cancel_update();
    ui_log::warn("CharDB", "Cancelling character database update...");
    Ok(())
}

#[tauri::command]
async fn get_character_data_path() -> Result<String, String> {
    Ok(character_data::character_data_path()
        .to_string_lossy()
        .to_string())
}

#[tauri::command]
async fn identify_mod_character(
    file_paths: Vec<String>,
) -> Result<Option<(String, String)>, String> {
    Ok(character_data::identify_mod_from_paths(&file_paths))
}

// ============================================================================
// HELPER FUNCTIONS
// ============================================================================

fn app_dir() -> PathBuf {
    xtra_datadir::dir() // repakxtra: its own folder, no longer %APPDATA%\Repak-X (shared with Repak X)
}

/// Directory for log files - placed next to the executable for easy access
fn log_dir() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            return exe_dir.join("Logs");
        }
    }
    // Fallback to config-based app_dir if current_exe fails
    app_dir()
}

fn save_state(state: &AppState) -> std::io::Result<()> {
    if cfg!(test) {
        return Ok(()); // repakxtra: tests never touch the real settings
    }
    if SETTINGS_UNREAD.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(std::io::Error::other(UNREAD));
    }
    let mods = state.game_path.clone();
    save_state_in(&app_dir(), state)?;
    crate::xtra_lock::mods(mods); // repakxtra: the folder the lock resolves a caller's path against
    Ok(())
}

fn save_state_in(dir: &Path, state: &AppState) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("repakxtra-state.json"); // repakxtra: its own file, so an open Repak X never overwrites it
    // repakxtra: written beside it, then swapped in, so a crash mid-save never leaves half a file (load would reset it)
    let tmp = dir.join("repakxtra-state.json.tmp");
    let mut file = File::create(&tmp)?;
    write_state(&mut file, state)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, &path)
}

/// repakxtra: in one write. Token by token, each one was a write of its own while the app state is locked (61 ms at 355 mods).
fn write_state(to: &mut impl std::io::Write, state: &AppState) -> std::io::Result<()> {
    to.write_all(&serde_json::to_vec_pretty(state)?)
}

/// repakxtra: read whole, then parsed. Parsed straight from the file, each byte was a read of its own (150 ms at 355 mods).
fn read_state(from: &mut impl std::io::Read) -> Result<AppState, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    from.read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The settings file is there but could not be read: this run shows defaults, which must never be saved over it.
static SETTINGS_UNREAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const UNREAD: &str = "Your settings could not be read when the app opened, so nothing is saved until you restart it.";

fn load_state() -> AppState {
    // repakxtra: its own state file. Until it is in the new folder (it was in use when the folder moved), the old one.
    // A new user's first start reads Repak X's state.json as its starting point
    let old = xtra_datadir::old_dir();
    let path = [app_dir().join("repakxtra-state.json"), old.join("repakxtra-state.json"), old.join("state.json")]
        .into_iter().find(|p| p.try_exists().unwrap_or(true)).unwrap_or_else(|| app_dir().join("repakxtra-state.json"));
    load_state_from(&path, &app_dir()).unwrap_or_else(|e| {
        error!("{} could not be opened ({}), nothing is saved until a restart", path.display(), e);
        SETTINGS_UNREAD.store(true, std::sync::atomic::Ordering::Relaxed);
        AppState::default()
    })
}

/// Defaults when there is no file or its text is damaged. An error when the file is there and stays closed to us.
fn load_state_from(path: &Path, dir: &Path) -> std::io::Result<AppState> {
    let mut waits = 0;
    let bytes = loop {
        match std::fs::read(path) {
            Ok(bytes) => break bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(AppState::default()),
            Err(e) if waits == 20 => return Err(e),
            Err(_) => { // a virus scanner or a backup tool holds a file for moments at a time
                waits += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    };
    Ok(read_state(&mut &bytes[..]).unwrap_or_else(|e| {
        // Keep the unreadable file: the next save would otherwise overwrite it
        error!("{} is unreadable ({}), starting with defaults", path.display(), e);
        // repakxtra: beside its own state, never into Repak X's folder
        let _ = std::fs::copy(path, dir.join(format!("{}.bad", path.file_name().unwrap_or_default().to_string_lossy())));
        AppState::default()
    }))
}

/// Opening block of the log drawer: the facts every support conversation opens
/// by asking for. Emitted from `setup()` into the replay buffer, so it is the
/// first thing the drawer shows once the webview mounts.
fn emit_session_banner(app: &tauri::App) {
    let version = app.package_info().version.to_string();
    ui_log::info("Startup", format!("Repak-X v{} starting", version));
    ui_log::debug(
        "Startup",
        format!("Platform: {} {}", std::env::consts::OS, std::env::consts::ARCH),
    );

    let mods_dir = app
        .try_state::<Arc<Mutex<AppState>>>()
        .and_then(|state| state.lock().ok().map(|s| s.game_path.clone()));

    match mods_dir {
        Some(path) if path.as_os_str().is_empty() => {
            ui_log::warn("Startup", "No mods folder configured yet");
        }
        Some(path) if !path.exists() => {
            ui_log::warn(
                "Startup",
                format!("Mods folder is missing: {}", path.display()),
            );
        }
        Some(path) => {
            ui_log::info("Startup", format!("Mods folder: {}", path.display()));
        }
        None => {
            ui_log::warn("Startup", "Could not read the saved mods folder");
        }
    }

    ui_log::debug(
        "Startup",
        format!("Log file: {}", log_dir().join("repakx.log").display()),
    );
}

/// repakxtra: the log appends, so nothing can empty it under a running copy, and rolls over to repakx.old.log at start and
/// past LOG_CAP, so the previous file is always kept and the pair stays under 2 x LOG_CAP.
const LOG_CAP: u64 = 10 * 1024 * 1024;
struct RollingLog {
    path: PathBuf,
    file: File,
    size: u64,
}
impl RollingLog {
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self { size: file.metadata().map(|m| m.len()).unwrap_or(0), path, file })
    }
}
impl std::io::Write for RollingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.size > LOG_CAP {
            if let Ok(next) = Self::open(self.path.clone()) {
                *self = next;
            }
        }
        let n = self.file.write(buf)?;
        self.size += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Says when a line was logged, so it is on disk a moment later: a native crash or a kill never reaches the panic hook.
struct Logged<W> {
    to: W,
    line: std::sync::mpsc::SyncSender<()>,
}
impl<W: std::io::Write> std::io::Write for Logged<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(buf)?;
        let _ = self.line.try_send(()); // full: the next flush takes this line too
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

fn setup_logging() {
    // Try exe-relative Logs folder first
    let log_dir = log_dir();
    let log_file = log_dir.join("repakx.log");

    // Attempt to create the log directory
    let log_file_result = std::fs::create_dir_all(&log_dir).and_then(|_| RollingLog::open(log_file.clone()));

    let final_log_file = match log_file_result {
        Ok(file) => {
            // Successfully created log file at exe-relative location
            eprintln!("Logging to: {}", log_file.display());
            file
        }
        Err(e) => {
            // Fallback to temp directory if exe-relative fails
            eprintln!("Failed to create log at {}: {}", log_file.display(), e);
            let temp_log = std::env::temp_dir().join("repakx.log");
            eprintln!("Fallback logging to: {}", temp_log.display());
            RollingLog::open(temp_log).expect("Failed to create log file even in temp directory")
        }
    };

    // Buffered: simplelog takes a global lock and writes per log call, so an
    // unbuffered File turned every line into its own syscall while holding that
    // lock -- which also serialised the parallel mod scan on the logger.
    let buffered_log_file = std::io::BufWriter::with_capacity(64 * 1024, final_log_file);
    let (line, lines) = std::sync::mpsc::sync_channel(1);
    let buffered_log_file = Logged { to: buffered_log_file, line };

    // The file sink used to run at Debug in every build, so release users paid
    // the full cost of scan-time diagnostics. Debug detail stays in debug builds.
    let file_level = if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };

    let _ = CombinedLogger::init(vec![
        TermLogger::new(
            log::LevelFilter::Info,
            Config::default(),
            TerminalMode::Mixed,
            ColorChoice::Auto,
        ),
        WriteLogger::new(file_level, Config::default(), buffered_log_file),
    ]);

    std::thread::spawn(move || while lines.recv().is_ok() { log::logger().flush(); });

    // Buffering means a crash would otherwise drop the tail of the log, which is
    // exactly the part worth having. Flush it before the default hook prints.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::logger().flush();
        default_hook(info);
    }));
}

#[cfg(test)]
mod log_tests {
    // its own process: the logger is the whole process's
    #[test]
    fn a_line_is_in_the_log_file_while_the_app_still_runs() {
        const CHILD: &str = "REPAKXTRA_TEST_LOG";
        if std::env::var_os(CHILD).is_none() {
            let out = crate::hidden_command(std::env::current_exe().unwrap())
                .args(["--nocapture", "--exact", "log_tests::a_line_is_in_the_log_file_while_the_app_still_runs"])
                .env(CHILD, "1").output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        super::setup_logging();
        let last = format!("the last line of {}", std::process::id());
        log::info!("{last}");
        let log = super::log_dir().join("repakx.log");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !std::fs::read_to_string(&log).unwrap_or_default().contains(&last) {
            assert!(std::time::Instant::now() < until, "it is still only in memory");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] // repakxtra: Deserialize for xtra_details_cache
struct ModDetails {
    mod_name: String,
    mod_type: String,
    character_name: String,
    category: String,
    character_id: String,
    file_count: usize,
    total_size: u64,
    files: Vec<String>,
    is_iostore: bool,
    is_encrypted: bool,
    has_blueprint: bool,
    is_hybrid: bool,
    /// repakxtra: `files` holds only what the Library reads (xtra_library_files.rs), not the whole list
    #[serde(default)]
    files_partial: bool,
    /// repakxtra: that part, worked out once when the mod is read and kept in the saved cache (never sent itself)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library_files: Option<Vec<String>>,
    /// repakxtra: of an IoStore mod's `files`, how many came from its .utoc (the .pak's own follow): the conflict check
    /// reads that part from here instead of the disk
    #[serde(default)]
    utoc_files: Option<usize>,
    /// repakxtra: one half of it (its .utoc, its .pak) could not be listed this time: `files` lacks that half, so nothing is told from
    /// what is not there. Never in the cache, so the next ask reads it again
    #[serde(skip)]
    unlisted: bool,
}

impl ModDetails {
    /// A mod can carry a saved layout in a table without containing a Blueprint.
    fn has_layout_package(&self) -> bool {
        self.has_blueprint || self.files.iter().any(|file| crate::xtra_layout::layout_package(file))
    }

    /// repakxtra: its .utoc is the half that could not be listed: no check has anything to read. (Without its .pak half a check still
    /// finds what it finds, and clears nothing.)
    fn unread(&self) -> bool {
        self.unlisted && self.utoc_files.is_none()
    }
}

#[tauri::command]
async fn get_mod_details(
    mod_path: String,
    _detect_blueprint: Option<bool>,
    full_files: Option<bool>, // repakxtra: the whole file list (the details panel); otherwise only what the Library reads
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<ModDetails, String> {
    // repakxtra: a blocking thread, so a library's worth of these at once never starves the other commands' workers
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(mod_path);
        let short = full_files != Some(true);
        let mut details = read_mod_details(&path, crate::xtra_bundle::companion(&path, "utoc"), &state, short)?;
        let library = details.library_files.take();
        if short && !details.files_partial {
            details.files = library.unwrap_or_else(|| xtra_library_files::library_files(&details.files));
            details.files_partial = true;
        }
        Ok(details)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// repakxtra: runs a slow file command's work on a blocking thread. `#[tauri::command(async)]` alone runs it on one of
/// the async workers every other command shares (one per CPU thread), so two slow ones stalled the app on a 2-thread PC.
pub(crate) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

/// repakxtra: the Library's copy of cached details: every field but the whole file list, which stays in the cache.
/// repakxtra: the Library's copy of every mod in `mod_paths` the details cache already holds unchanged, in one call
/// instead of one get_mod_details each (a start with a warm cache asked 286 times). The rest are left out: the
/// frontend reads those one by one with get_mod_details.
#[tauri::command]
async fn get_cached_mod_details(
    mod_paths: Vec<String>,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<std::collections::HashMap<String, ModDetails>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        saved_details(&state);
        // the fingerprints (file times and sizes) before the lock, which the other commands share
        let fingerprint = |p: &String| {
            let path = PathBuf::from(p);
            let print = mod_fingerprint(&path);
            (path, print)
        };
        // Four workers help on longer lists. Preserve input order for rename adoption below.
        let prints = if mod_paths.len() < 8 {
            mod_paths.iter().map(fingerprint).collect()
        } else {
            crate::xtra_scan_pass::look(&mod_paths, fingerprint)
        };
        let mut st = state.lock().unwrap();
        let mut out = std::collections::HashMap::new();
        for (key, (path, print)) in mod_paths.into_iter().zip(prints) {
            adopt_moved_details(&mut st, &path, &print); // repakxtra
            if let Some((cached, d)) = st.mod_details_cache.get_mut(&path) {
                if *cached == print {
                    if let Some(copy) = library_copy(d) {
                        out.insert(key, copy);
                    }
                }
            }
        }
        out
    })
    .await
    .map_err(|e| e.to_string())
}

/// Last launch's mod details into memory, once: whoever asks while they load waits, or a warm start would read every mod again.
fn saved_details(state: &Mutex<AppState>) {
    static LOADED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    LOADED.get_or_init(|| {
        let saved = xtra_details_cache::load();
        let mut st = state.lock().unwrap();
        for (path, entry) in saved {
            st.mod_details_cache.entry(path).or_insert(entry);
        }
    });
}

fn library_copy(d: &mut ModDetails) -> Option<ModDetails> {
    d.library_files.as_ref()?;
    let files = std::mem::take(&mut d.files);
    let mut copy = d.clone(); // without its files, so only the small fields are copied
    d.files = files;
    copy.files = copy.library_files.take()?;
    copy.files_partial = true;
    Some(copy)
}

/// The body of [`get_mod_details`], callable from other commands.
///
/// Split out so the Asset Explorer can build its index over every installed
/// mod through the same mtime-keyed cache instead of issuing one IPC round-trip
/// per mod and re-opening PAKs the main window has already read.
fn compute_mod_details(
    path: &PathBuf,
    state: &Arc<Mutex<AppState>>,
) -> Result<ModDetails, String> {
    compute_mod_details_for(path, crate::xtra_bundle::companion(path, "utoc"), state)
}

/// Whether a file's name says Blueprint: BP_Something, WBP_Something, Something_C, SomethingBP, or a Blueprints folder.
pub(crate) fn named_as_blueprint(file: &str) -> bool {
    let path = file.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or("");
    name.starts_with("bp_") || name.starts_with("wbp_") || name.contains("_c.") || name.contains("bp.") || name.ends_with("bp") || path.contains("/blueprints/")
}

fn compute_mod_details_for(
    path: &PathBuf,
    utoc_path: PathBuf,
    state: &Arc<Mutex<AppState>>,
) -> Result<ModDetails, String> {
    read_mod_details(path, utoc_path, state, false)
}

// One fingerprint and cache lookup per request. A Library response leaves the full list in the cache.
fn read_mod_details(
    path: &PathBuf,
    utoc_path: PathBuf,
    state: &Arc<Mutex<AppState>>,
    short: bool,
) -> Result<ModDetails, String> {
    let reply = |d: &mut ModDetails| {
        if short {
            if let Some(copy) = library_copy(d) { return copy; }
        }
        d.clone()
    };
    let path = path.clone();

    debug!("Getting details for mod: {}", path.display());

    if !crate::xtra_look::exists(&path) {
        return Err(format!("Mod file does not exist: {}", path.display()));
    }

    // --- Cache check ---
    let fingerprint = mod_fingerprint_for(&path, &utoc_path);

    {
        let mut state_guard = state.lock().unwrap();
        adopt_moved_details(&mut state_guard, &path, &fingerprint); // repakxtra
        if let Some((cached_fingerprint, cached_details)) =
            state_guard.mod_details_cache.get_mut(&path)
        {
            if *cached_fingerprint == fingerprint {
                // Once per mod, and a hit is the uninteresting case
                debug!("Cache hit for mod: {}", path.display());
                return Ok(reply(cached_details));
            } else {
                info!("Cache stale for mod: {} (files changed)", path.display());
            }
        }
    }
    debug!("Cache miss for mod: {}, opening PAK...", path.display());
    crate::xtra_look::again(); // the read below can take long: what is asked after it is asked anew
    let _reading = xtra_parse_guard::reading(&path, &format!("{fingerprint:?}"))?; // repakxtra: crash-loop guard
    // --- End cache check ---

    // Check if it's IoStore (has .utoc file) BEFORE trying to open the PAK
    // Obfuscated IoStore mods have encrypted PAK indexes with zeroed EncryptionKeyGuid,
    // which causes repak to fail. For IoStore mods we read the file list from .utoc instead.
    let is_iostore = utoc_path.exists();

    let mut pak_size = None;
    let mut is_hybrid = false;
    let mut utoc_count = None; // repakxtra: see ModDetails::utoc_files
    let mut unlisted = false; // repakxtra: see ModDetails::unlisted
    let files: Vec<String> = if is_iostore {
        // For IoStore, read from utoc (handles both normal and obfuscated containers)
        let mut utoc_files: Vec<String> = crate::xtra_details_direct::utoc_files(&utoc_path) // repakxtra: off the tool's lock
            .unwrap_or_else(|e| { // repakxtra: an error is not an empty mod
                warn!("{}: {e}", utoc_path.display());
                unlisted = true;
                Vec::new()
            })
            .into_iter()
            .map(|entry| entry.file_path)
            .collect();
        utoc_count = (!unlisted).then_some(utoc_files.len()); // repakxtra

        // For Hybrid detection: Check if the .pak file also contains raw assets.
        // Any enabled/disabled name, so a turned-off hybrid mod still reads as one.
        if path.exists() {
            let listed = crate::xtra_details_direct::pak_list(&path); // repakxtra: off the tool's lock
            if let Err(e) = &listed {
                warn!("{}: its .pak could not be listed: {e}", path.display()); // repakxtra
                unlisted = true;
            }
            if let Ok(listing) = listed {
                let has_raw_assets = listing.files.iter().any(|entry| {
                    let lower = entry.path.to_lowercase();
                    !lower.contains("chunknames") && !lower.contains("patched_files")
                });

                if has_raw_assets {
                    info!("[Detection] Found legacy PAK alongside IoStore bundle (Hybrid!)");
                    is_hybrid = true;
                }

                if !listing.files.is_empty() {
                    pak_size = Some(listing.total_uncompressed_bytes);
                    utoc_files.extend(listing.files.into_iter().map(|e| e.path));
                }
            }
        }

        utoc_files
    } else {
        let listing = crate::xtra_details_direct::pak_list(&path) // repakxtra: off the tool's lock
            .map_err(|e| format!("Failed to read PAK: {}", e))?;
        pak_size = Some(listing.total_uncompressed_bytes);
        listing.files.into_iter().map(|e| e.path).collect()
    };

    let file_count = files.len();

    debug!("PAK contains {} files", file_count);
    if file_count > 0 && file_count <= 10 {
        info!("Files: {:?}", files);
    } else if file_count > 10 {
        info!("First 10 files: {:?}", &files[..10]);
    }

    // Determine mod type using the detailed function
    let characteristics = crate::utils::classify_files(&files);
    info!("Detected mod type: {}", characteristics.mod_type);
    debug!("Character name: {}", characteristics.character_name);
    debug!("Category: {}", characteristics.category);

    // Run fast Blueprint detection using filename heuristics
    let has_blueprint = files.iter().any(|f| named_as_blueprint(f));

    if has_blueprint {
        info!("Blueprint detected via filename patterns");
    }

    // Get total size:
    //   - IoStore: prefer .ucas size (the actual content blob)
    //   - PAK: prefer the summed uncompressed content size from list_pak (richer than the
    //          on-disk PAK file size, which includes compression + headers)
    //   - Fallback: on-disk file size
    let ucas_path_for_size = utoc_path.with_extension("ucas");
    let total_size = if is_iostore && ucas_path_for_size.exists() {
        std::fs::metadata(&ucas_path_for_size)
            .map(|m| m.len())
            .unwrap_or(0)
    } else if let Some(size) = pak_size {
        size
    } else {
        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
    };

    let mod_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown")
        .to_string();

    // Check encryption: whether the IoStore container is AES-encrypted (the game's Season 11 check reports these)
    // repakxtra: a .pak alone never: every mod .pak for this game has an encrypted index, so it said Encrypted for all of them
    let is_encrypted = is_iostore && crate::xtra_details_direct::encrypted(&utoc_path).unwrap_or(false); // repakxtra: off the tool's lock

    let details = ModDetails {
        mod_name,
        mod_type: characteristics.mod_type,
        character_name: characteristics.character_name,
        category: characteristics.category,
        character_id: characteristics.character_id,
        file_count,
        total_size,
        files,
        is_iostore,
        is_encrypted,
        has_blueprint,
        is_hybrid,
        files_partial: false,
        library_files: None,
        utoc_files: utoc_count,
        unlisted,
    };
    let mut details = ModDetails { library_files: Some(xtra_library_files::library_files(&details.files)), ..details }; // repakxtra

    // --- Cache store ---
    if !unlisted { // repakxtra: read again by the next ask
        let response = reply(&mut details);
        let mut state_guard = state.lock().unwrap();
        state_guard
            .mod_details_cache
            .insert(path.clone(), (fingerprint, details));
        xtra_details_cache::mark_dirty(); // repakxtra
        debug!("Cached details for mod: {}", path.display());
        return Ok(response);
    }
    // --- End cache store ---

    Ok(details)
}

/// Build the merged asset index the Asset Explorer window renders.
///
/// One IPC round-trip for every mod at once. The per-mod work goes through
/// [`compute_mod_details`], so anything the main window has already looked at
/// is served from the mtime-keyed cache and only genuinely new or changed mods
/// pay for a PAK open.
#[tauri::command]
async fn get_asset_explorer_index(
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<asset_explorer::AssetExplorerIndex, String> {
    let state = (*state).clone();
    crate::blocking(move || asset_explorer_index(&state)).await // repakxtra: the scan opens every mod, off the async workers
}

fn asset_explorer_index(
    state: &Arc<Mutex<AppState>>,
) -> Result<asset_explorer::AssetExplorerIndex, String> {
    use asset_explorer::{
        classify_asset, clean_mod_display_name, is_metadata_path,
        normalize_asset_path, AssetExplorerFailure, AssetExplorerMod,
    };

    let started = std::time::Instant::now();

    // Snapshot what we need and drop the guard: compute_mod_details takes the
    // same lock per mod, so holding it across the whole scan would deadlock.
    let (game_path, root_folder_name) = {
        let guard = state.lock().unwrap();
        let game_path = guard.game_path.clone();
        let root_folder_name = game_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("~mods")
            .to_string();
        (game_path, root_folder_name)
    };

    if !game_path.exists() {
        ui_log::error(
            "Asset Explorer",
            "Mods folder does not exist - cannot build asset index",
        );
        return Err(format!("Game path does not exist: {}", game_path.display()));
    }

    ui_log::info("Asset Explorer", "Building asset index for all mods...");

    let inner = state.clone();
    let mut mods: Vec<AssetExplorerMod> = Vec::new();
    let mut failed: Vec<AssetExplorerFailure> = Vec::new();
    let mut total_assets = 0usize;

    for entry in WalkDir::new(&game_path).into_iter().filter_entry(crate::xtra_bundle::not_staging) /* repakxtra */.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() {
            continue;
        }

        // Same set the mods list shows: enabled, disabled and backed-up bundles.
        let ext = path.extension().and_then(|s| s.to_str());
        if ext != Some("pak") && ext != Some("pak_disabled") && ext != Some("bak_repak") {
            continue;
        }

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let display_name = clean_mod_display_name(&file_name);

        let details = match compute_mod_details(&path.to_path_buf(), &inner) {
            Ok(d) => d,
            Err(e) => {
                ui_log::warn(
                    "Asset Explorer",
                    format!("Skipped unreadable mod {}: {}", file_name, e),
                );
                failed.push(AssetExplorerFailure {
                    path: path.to_string_lossy().to_string(),
                    display_name,
                    error: e,
                });
                continue;
            }
        };

        // Folder id matches get_pak_files so the explorer's folder filter and
        // the main window's folder tree label the same mod the same way.
        let folder_id = path.parent().and_then(|parent| {
            if parent == game_path {
                Some(root_folder_name.clone())
            } else {
                parent
                    .strip_prefix(&game_path)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .ok()
            }
        });

        // Normalize once, here, so both listing sources land in the same tree
        // and identical assets from different mods actually collide.
        let mut files: Vec<String> = Vec::with_capacity(details.files.len());
        let mut kinds: Vec<&'static str> = Vec::with_capacity(details.files.len());
        let mut seen = std::collections::HashSet::new();
        for raw in &details.files {
            if is_metadata_path(raw) {
                continue;
            }
            let normalized = normalize_asset_path(raw);
            if normalized.is_empty() {
                continue;
            }
            // A hybrid mod lists the same asset from its .utoc and its .pak;
            // that is one asset, not a conflict with itself.
            if !seen.insert(normalized.clone()) {
                continue;
            }
            kinds.push(classify_asset(&normalized).id());
            files.push(normalized);
        }

        total_assets += files.len();

        mods.push(AssetExplorerMod {
            path: path.to_string_lossy().to_string(),
            display_name,
            enabled: ext == Some("pak"),
            priority: crate::xtra_conflicts::displayed(crate::xtra_conflicts::rank_of(path).1), // repakxtra: an off mod too
            folder_id,
            category: details.category,
            character_name: details.character_name,
            character_id: details.character_id,
            is_iostore: details.is_iostore,
            total_size: details.total_size,
            files,
            kinds,
        });
    }

    mods.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));

    ui_log::info(
        "Asset Explorer",
        format!(
            "Indexed {} asset(s) across {} mod(s){} ({}ms)",
            total_assets,
            mods.len(),
            if failed.is_empty() {
                String::new()
            } else {
                format!(", {} unreadable", failed.len())
            },
            started.elapsed().as_millis()
        ),
    );

    Ok(asset_explorer::AssetExplorerIndex {
        mods,
        failed,
        total_assets,
    })
}

#[derive(Clone, Serialize, Deserialize)]
struct ModClash {
    file_path: String,
    mod_paths: Vec<String>,
    // repakxtra: the files both mods change, so the conflicts screen can say what they replace (custom/ConflictsPanel.tsx)
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SingleModConflict {
    conflicting_mod_path: String,
    conflicting_mod_name: String,
    overlapping_files: Vec<String>,
    priority_comparison: String,
    affected_characters: Vec<String>,
}

/// repakxtra: the clashes, or for the Library's badges each enabled mod's path once and the clashing pairs by their place in that list.
#[derive(Serialize)]
#[serde(untagged)]
enum Clashes {
    Full(Vec<ModClash>),
    Pairs { paths: Vec<String>, pairs: Vec<(usize, usize)> },
}

#[tauri::command]
async fn check_mod_clashes(
    quiet: Option<bool>,
    pairs_only: Option<bool>, // repakxtra: Library badges only need the two paths
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Clashes, String> {
    // repakxtra: only the path under the lock: the scan below no longer holds every other command up (it runs by itself
    // in the background whenever enabled mods change). It reads files and calls the native tool, so it runs on a
    // blocking thread, one scan at a time (a second request waits, then mostly hits the file-list cache).
    static ONE_SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let game_path = state.lock().unwrap().game_path.clone();
    let _turn = ONE_SCAN.lock().await;
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || scan_mod_clashes(quiet == Some(true), pairs_only == Some(true), &game_path, &state))
        .await
        .map_err(|e| format!("Conflict check stopped: {e}"))?
}

/// A mod's file list as the conflict check reads it: a container's files with the loose ones of its .pak, else the .pak's.
/// From the saved mod details when they are current: after a restart the check then reads no mod from the disk again.
fn clash_files_from_details(state: &Arc<Mutex<AppState>>, pak: &Path, is_iostore: bool) -> Option<Vec<String>> {
    let fingerprint = mod_fingerprint(pak);
    let mut st = state.lock().unwrap();
    adopt_moved_details(&mut st, pak, &fingerprint); // repakxtra
    let (cached, d) = st.mod_details_cache.get(pak)?;
    if *cached != fingerprint || d.files_partial || d.unlisted || d.is_iostore != is_iostore {
        return None;
    }
    match (is_iostore, d.utoc_files) {
        (true, Some(n)) if n <= d.files.len() => Some(crate::xtra_conflicts::with_loose(d.files[..n].to_vec(), &d.files[n..])),
        (false, _) => Some(d.files.clone()),
        _ => None,
    }
}

fn clash_files(pak: &Path, toc: Option<&Path>) -> Result<Vec<String>, String> {
    // Other callers of the shared cache need the two indexes separately.
    let raw = || crate::xtra_conflicts::files_cached(pak, None, || crate::xtra_details_direct::pak_names(pak));
    let Some(toc) = toc else { return raw().map(|f| f.as_ref().clone()) };
    let assets = crate::xtra_conflicts::files_cached(pak, Some(toc), || {
        Ok(crate::xtra_details_direct::utoc_files(toc)?.into_iter().map(|e| e.file_path).collect())
    })?;
    Ok(crate::xtra_conflicts::with_loose(assets.as_ref().clone(), &raw()?))
}

#[test]
fn cached_conflicts_include_both_halves_of_a_hybrid_mod() {
    let dir = tempfile::tempdir().unwrap();
    let pak = dir.path().join("Hybrid.pak");
    std::fs::write(&pak, b"pak").unwrap();
    std::fs::write(pak.with_extension("utoc"), b"toc").unwrap();
    let mut state = AppState::default();
    let details: ModDetails = serde_json::from_value(serde_json::json!({
        "mod_name":"Hybrid", "mod_type":"Skin", "character_name":"", "category":"", "character_id":"",
        "file_count":2, "total_size":6, "files":["A.uasset","Bank.bnk"], "is_iostore":true, "is_encrypted":false,
        "has_blueprint":false, "is_hybrid":true, "utoc_files":1
    })).unwrap();
    state.mod_details_cache.insert(pak.clone(), (mod_fingerprint(&pak), details));
    let state = Arc::new(Mutex::new(state));
    assert_eq!(clash_files_from_details(&state, &pak, true).unwrap(), ["A.uasset", "Bank.bnk"]);
    state.lock().unwrap().mod_details_cache.get_mut(&pak).unwrap().1.files_partial = true;
    assert!(clash_files_from_details(&state, &pak, true).is_none());
}

fn scan_mod_clashes(quiet: bool, pairs_only: bool, game_path: &Path, state: &Arc<Mutex<AppState>>) -> Result<Clashes, String> {
    let started = std::time::Instant::now();

    if !quiet { // repakxtra
    ui_log::info("Conflicts", "Checking enabled mods for file conflicts...");
    }

    if !game_path.exists() {
        ui_log::error("Conflicts", "Mods folder does not exist - cannot check conflicts");
        return Err("Game path does not exist".to_string());
    }

    let mut mods_info: Vec<crate::xtra_conflicts::Container> = Vec::new();

    // Scan all enabled mods
    for entry in WalkDir::new(&game_path).into_iter().filter_entry(crate::xtra_bundle::library_walk) /* repakxtra */.filter_map(|e| e.ok()) {
        let path = entry.path();

        // Only check enabled .pak files
        // repakxtra: by name first, which asks the disk nothing
        if path.extension().and_then(|s| s.to_str()) != Some("pak") || path.is_dir() || crate::xtra_builtins::is_own(path) {
            continue;
        }

        // A Special mod and a regular mod never count as tied.
        let priority = crate::xtra_conflicts::rank_of(path);

        // Check if it's IoStore
        let mut utoc_path = path.to_path_buf();
        utoc_path.set_extension("utoc");
        let is_iostore = utoc_path.exists();

        let toc = is_iostore.then_some(utoc_path.as_path());
        let listed = crate::xtra_conflicts::combined_cached(path, toc, || {
            clash_files_from_details(state, path, is_iostore).map(Ok).unwrap_or_else(|| clash_files(path, toc))
        });
        let files = {
            match listed {

                Ok(f) => f,
                Err(e) => {
                    if !quiet { ui_log::warn( // repakxtra
                        "Conflicts",
                        format!(
                            "Skipped unreadable PAK {}: {}",
                            path.file_name().unwrap_or_default().to_string_lossy(),
                            e
                        ),
                    ); }
                    continue;
                }
            }
        };

        mods_info.push(crate::xtra_conflicts::Container {
            path: path.to_path_buf(),
            priority,
            files,
        });
    }

    let analyzed = mods_info.len();
    if !quiet { ui_log::debug("Conflicts", format!("Analyzed {} enabled mod(s)", analyzed)); } // repakxtra
    if pairs_only { // repakxtra
        let pairs = crate::xtra_conflicts::find_pairs(&mods_info);
        return Ok(Clashes::Pairs { paths: mods_info.iter().map(|m| m.path.to_string_lossy().into_owned()).collect(), pairs });
    }

    // repakxtra: same priority and overlapping assets, compared by normalized path (xtra_conflicts::find)
    let mut clashes: Vec<ModClash> = Vec::new();
    use std::collections::HashSet;

    for (i, j, overlapping_files) in crate::xtra_conflicts::find(&mods_info) {
        let (mod1, mod2) = (&mods_info[i], &mods_info[j]);
        let priority = crate::xtra_conflicts::rank_label(mod1.priority); // repakxtra
        {
            {
                {
                    // Found a clash! These two mods modify the same files
                    let mod_paths = vec![
                        mod1.path.to_string_lossy().to_string(),
                        mod2.path.to_string_lossy().to_string(),
                    ];
                    // Build a description showing which characters are affected
                    let mut affected_characters = HashSet::new();

                    // Extract character IDs from overlapping file paths
                    for file_path in &overlapping_files {
                        // Look for pattern like "Characters/1050/" or "1050/1050800/"
                        if let Some(char_match) = file_path.split('/').find(|s| {
                            s.len() == 4
                                && s.chars().all(|c| c.is_ascii_digit())
                                && s.starts_with("10")
                        }) {
                            affected_characters.insert(char_match.to_string());
                        }
                    }

                    let character_info = if !affected_characters.is_empty() {
                        let char_ids: Vec<String> = affected_characters.iter().cloned().collect();
                        format!("Characters: {} - ", char_ids.join(", "))
                    } else {
                        String::new()
                    };

                    let clash_description = format!(
                        "{}Priority: {} - {} overlapping file(s)",
                        character_info,
                        priority,
                        overlapping_files.len()
                    );

                    info!(
                        "Found clash between {} and {} at priority {} ({} overlapping files, characters: {:?})",
                        mod1.path.file_name().unwrap_or_default().to_string_lossy(),
                        mod2.path.file_name().unwrap_or_default().to_string_lossy(),
                        priority,
                        overlapping_files.len(),
                        affected_characters
                    );

                    clashes.push(ModClash {
                        file_path: clash_description,
                        mod_paths,
                        files: overlapping_files, // repakxtra
                    });
                }
            }
        }
    }
    if quiet { // repakxtra
    } else if clashes.is_empty() {
        ui_log::success(
            "Conflicts",
            format!(
                "No conflicts found across {} enabled mod(s) ({}ms)",
                analyzed,
                started.elapsed().as_millis()
            ),
        );
    } else {
        ui_log::warn(
            "Conflicts",
            format!(
                "Found {} conflict(s) across {} enabled mod(s) ({}ms)",
                clashes.len(),
                analyzed,
                started.elapsed().as_millis()
            ),
        );
    }
    Ok(Clashes::Full(clashes))
}

#[tauri::command]
async fn check_single_mod_conflicts(
    mod_path: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<SingleModConflict>, String> {
    let target_path = PathBuf::from(&mod_path);

    if !target_path.exists() {
        return Err(format!("Mod file does not exist: {}", mod_path));
    }

    let game_path = {
        let state = state.lock().unwrap();
        state.game_path.clone()
    };

    if !game_path.exists() {
        return Err("Game path does not exist".to_string());
    }
    blocking(move || single_mod_conflicts(target_path, game_path)).await // repakxtra: off the async runtime
}

fn single_mod_conflicts(target_path: PathBuf, game_path: PathBuf) -> Result<Vec<SingleModConflict>, String> {
    use std::collections::{HashMap, HashSet};
    info!("Checking conflicts for mod: {}", target_path.display());

    // repakxtra: ! and the number apart (xtra_conflicts::rank)
    fn calculate_priority(path: &Path) -> crate::xtra_conflicts::Rank {
        crate::xtra_conflicts::rank_of(path)
    }

    // Helper to get files from a PAK or IoStore
    // repakxtra: keyed by xtra_conflicts::asset_key (a PAK's "Marvel/Content/X" and a .utoc's "/Game/X" are one asset),
    // read through the conflict check's cache
    fn get_pak_files(path: &Path) -> Result<HashMap<String, String>, String> {
        let utoc_path = crate::xtra_bundle::companion(path, "utoc"); // repakxtra
        let utoc = utoc_path.exists().then_some(utoc_path.as_path());
        let files = clash_files(path, utoc)?;
        Ok(files.iter().filter(|f| !crate::xtra_conflicts::is_metadata(f)).map(|f| (crate::xtra_conflicts::asset_key(f), f.clone())).collect())
    }

    // Get target mod info
    let target_priority = calculate_priority(&target_path);
    let target_files = get_pak_files(&target_path)?;

    info!(
        "Target mod has {} files at priority {}",
        target_files.len(),
        crate::xtra_conflicts::rank_label(target_priority)
    );

    let mut conflicts: Vec<SingleModConflict> = Vec::new();

    // Scan all other enabled mods
    for entry in WalkDir::new(&game_path).into_iter().filter_entry(crate::xtra_bundle::library_walk) /* repakxtra */.filter_map(|e| e.ok()) {
        let path = entry.path();

        if path.is_dir() || crate::xtra_builtins::is_own(path) {
            continue;
        }

        // Skip non-pak files
        let ext = path.extension().and_then(|s| s.to_str());
        if ext != Some("pak") {
            continue;
        }

        // Skip the target mod itself
        if path == target_path {
            continue;
        }

        // Get this mod's files
        let other_files = match get_pak_files(path) {
            Ok(files) => files,
            Err(e) => {
                warn!("Failed to read mod {:?}: {}", path, e);
                continue;
            }
        };

        // Find overlapping files, excluding metadata files like 'patched_files'
        let mut overlapping: Vec<String> = target_files
            .iter()
            .filter(|(key, _)| other_files.contains_key(*key))
            .map(|(_, f)| f)
            .filter(|f| !f.ends_with("patched_files") && !f.contains("/patched_files"))
            .cloned()
            .collect();
        overlapping.sort();

        if overlapping.is_empty() {
            continue;
        }

        // Calculate priority comparison
        let other_priority = calculate_priority(path);
        // Legacy suffixes can wrap, so use the game's order.
        let (a, b) = (crate::xtra_conflicts::rank_label(target_priority), crate::xtra_conflicts::rank_label(other_priority));
        let priority_comparison = match crate::xtra_conflicts::ordered(target_priority, other_priority) {
            _ if target_priority == other_priority => "Same priority (conflict!)".to_string(),
            Some(o) => format!("Target has {} priority ({a} vs {b})", if o.is_gt() { "higher" } else { "lower" }),
            None => format!("Load order not set by priority ({a} vs {b})"),
        };

        // Extract affected characters from overlapping files
        let mut affected_characters: HashSet<String> = HashSet::new();
        for file_path in &overlapping {
            if let Some(char_match) = file_path.split('/').find(|s| {
                s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()) && s.starts_with("10")
            }) {
                affected_characters.insert(char_match.to_string());
            }
        }

        let mod_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Unknown")
            .to_string();

        info!(
            "Found conflict with {} ({} overlapping files)",
            mod_name,
            overlapping.len()
        );

        conflicts.push(SingleModConflict {
            conflicting_mod_path: path.to_string_lossy().to_string(),
            conflicting_mod_name: mod_name,
            overlapping_files: overlapping,
            priority_comparison,
            affected_characters: affected_characters.into_iter().collect(),
        });
    }

    info!(
        "Found {} conflicts for mod {}",
        conflicts.len(),
        target_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    Ok(conflicts)
}

// ============================================================================
// PROTOCOL REGISTRATION (Portable App Support)
// ============================================================================

/// Registers the repakxtra:// protocol handler in Windows Registry (HKCU), for Claim role's answer.
/// Safe to call on every startup - it will just update the path if needed.
#[cfg(target_os = "windows")]
fn register_protocol_handler() -> Result<(), Box<dyn std::error::Error>> {
    use winreg::enums::*;
    use winreg::RegKey;

    let exe_path = std::env::current_exe()?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    register_protocol_at(&hkcu, &exe_path)
}

#[cfg(windows)]
fn register_protocol_at(hkcu: &winreg::RegKey, exe_path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let exe_path_str = exe_path.to_string_lossy();
    // repakxtra: its own scheme (Claim role's answer). repakx:// is Repak X's (its browser extension): an older
    // repakxtra pointed it here, so that is handed back by removing it when it still names this program.
    let scheme = format!(r"Software\Classes\{}", xtra_role::SCHEME);
    if let Ok(old) = hkcu.open_subkey(r"Software\Classes\repakx\shell\open\command") {
        let target: String = old.get_value("").unwrap_or_default();
        if target.to_lowercase().contains(&exe_path_str.to_lowercase()) {
            let _ = hkcu.delete_subkey_all(r"Software\Classes\repakx");
        }
    }

    // Create or open the protocol key
    let (protocol_key, _) = hkcu.create_subkey(&scheme)?;
    protocol_key.set_value("", &"URL:repakxtra Protocol")?;
    protocol_key.set_value("URL Protocol", &"")?;

    // Create the DefaultIcon key (optional, for nice icon in Windows)
    let (icon_key, _) = hkcu.create_subkey(format!(r"{scheme}\DefaultIcon"))?;
    icon_key.set_value("", &format!("\"{}\",0", exe_path_str))?;

    // Create the shell\open\command key
    let (command_key, _) = hkcu.create_subkey(format!(r"{scheme}\shell\open\command"))?;
    let command = format!("\"{}\" \"%1\"", exe_path_str);
    // Record the edition at launch, even for renamed ZIP copies. Keep older handlers too:
    // their only registration may be the command we are about to replace.
    let (copies, _) = hkcu.create_subkey(format!(r"Software\{}\PortableCopies", xtra_role::SCHEME))?;
    if let Ok(previous) = command_key.get_value::<String, _>("") {
        if let Some(path) = previous.strip_prefix('"').and_then(|s| s.strip_suffix("\" \"%1\"")) {
            if !path.eq_ignore_ascii_case(&exe_path_str) && path.to_ascii_lowercase().ends_with(".exe")
                && copies.get_raw_value(path).is_err()
            {
                copies.set_value(path, &path)?;
            }
        }
    }
    copies.set_value(exe_path.as_os_str(), &xtra_role::SCHEME)?;
    // Drive letters can be reassigned while a portable is unplugged.
    if let Some(volume) = callback_volume(exe_path) {
        if let Ok((volumes, _)) = copies.create_subkey("Volumes") {
            let _ = volumes.set_value(exe_path.as_os_str(), &volume);
        }
    }
    command_key.set_value("", &command)?;

    info!(
        "Registered {}:// protocol handler for: {}",
        xtra_role::SCHEME, exe_path_str
    );
    Ok(())
}

#[cfg(windows)]
fn callback_volume(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    if !path.is_absolute() { return None; }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut root = vec![0u16; path.len() + 1];
    let mut name = [0u16; 64];
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetVolumePathNameW(path: *const u16, root: *mut u16, size: u32) -> i32;
        fn GetVolumeNameForVolumeMountPointW(root: *const u16, name: *mut u16, size: u32) -> i32;
    }
    // A folder mount can have a different volume from its drive letter.
    // Inputs are terminated, both output lengths are in UTF-16 units.
    if unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0
        || unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), name.len() as u32) } == 0
    {
        return None;
    }
    let decode = |s: &[u16]| String::from_utf16(&s[..s.iter().position(|&c| c == 0)?]).ok();
    let (id, mount) = (decode(&name)?, decode(&root)?);
    Some(if mount.len() == 3 { id } else { format!("{id}|{mount}") })
}

#[cfg(all(windows, test))]
#[test]
fn installed_restart_remembers_a_renamed_portable() {
    let dir = tempfile::tempdir().unwrap();
    let portable = dir.path().join("my portable.exe");
    let installed = dir.path().join("installed.exe");
    std::fs::write(&portable, b"fixture").unwrap();
    let key = format!(r"Software\CallbackTest-{}", dir.path().file_name().unwrap().to_string_lossy());
    let user = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    struct TestKey<'a>(&'a winreg::RegKey, String);
    impl Drop for TestKey<'_> {
        fn drop(&mut self) { let _ = self.0.delete_subkey_all(&self.1); }
    }
    let (root, _) = user.create_subkey(&key).unwrap();
    let _cleanup = TestKey(&user, key);
    for exe in [&installed, &portable, &installed] {
        register_protocol_at(&root, exe).unwrap();
    }
    let (copies, _) = root.create_subkey(format!(r"Software\{}\PortableCopies", xtra_role::SCHEME)).unwrap();
    if let Some(volume) = callback_volume(&portable) {
        let volumes = copies.open_subkey("Volumes").unwrap();
        assert_eq!(volumes.get_value::<String, _>(portable.as_os_str()).unwrap(), volume);
    }
    let saved = copies.get_value::<String, _>(portable.as_os_str());
    assert_eq!(saved.unwrap(), xtra_role::SCHEME);

    // An older portable can be disconnected before the installed app reclaims its callback.
    let legacy = dir.path().join("disconnected").join("old portable.exe");
    register_protocol_at(&root, &legacy).unwrap();
    copies.delete_value(legacy.as_os_str()).unwrap();
    register_protocol_at(&root, &installed).unwrap();
    let displaced: String = copies.get_value(legacy.as_os_str()).unwrap();
    assert_eq!(displaced, legacy.to_string_lossy());
}

#[cfg(target_os = "linux")]
fn register_protocol_handler() -> Result<(), Box<dyn std::error::Error>> {
    // On Linux, register the protocol handler via .desktop file
    // This creates a user-local .desktop file in ~/.local/share/applications/

    let exe_path = std::env::current_exe()?;
    let exe_path_str = exe_path.to_string_lossy();

    // Create the .desktop file content
    let desktop_content = format!(
        r#"[Desktop Entry]
Type=Application
Name=Repak X
Comment=Marvel Rivals Mod Manager
Exec="{}" %u
Icon=repakx
Terminal=false
Categories=Game;Utility;
MimeType=x-scheme-handler/repakx;
StartupNotify=true
"#,
        exe_path_str
    );

    // Get the applications directory
    if let Some(home) = dirs::home_dir() {
        let applications_dir = home.join(".local/share/applications");
        std::fs::create_dir_all(&applications_dir)?;

        let desktop_file = applications_dir.join("repakx.desktop");
        std::fs::write(&desktop_file, desktop_content)?;

        // Update the MIME database to register the handler
        // This is done via xdg-mime or update-desktop-database
        let _ = std::process::Command::new("update-desktop-database")
            .arg(&applications_dir)
            .output();

        // Also try to set as default handler
        let _ = std::process::Command::new("xdg-mime")
            .args(["default", "repakx.desktop", "x-scheme-handler/repakx"])
            .output();

        info!(
            "Registered repakx:// protocol handler for Linux: {}",
            exe_path_str
        );
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn register_protocol_handler() -> Result<(), Box<dyn std::error::Error>> {
    // On macOS, protocol handlers are registered via Info.plist in the app bundle
    // This is typically done at build time, not runtime
    // For now, just log that it's not implemented
    info!("macOS protocol handler registration is handled via Info.plist at build time");
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn register_protocol_handler() -> Result<(), Box<dyn std::error::Error>> {
    // No-op on other platforms
    Ok(())
}

// ============================================================================
// DEEP LINK PROTOCOL HANDLER
// ============================================================================

fn handle_deep_link_url(url: &str, app_handle: &tauri::AppHandle) {
    if xtra_role::on_link(url, app_handle) { return; } // repakxtra: Claim role's answer, before the log line (its state stays out of the log)
    // repakxtra: no install links. Installing from a browser extension is Repak X's (its repakx:// scheme)
    ui_log::warn("Links", format!("Ignored an unknown link: {}", url.split('?').next().unwrap_or("")));
}

// ============================================================================
// MAIN
// ============================================================================

fn main() {
    #[cfg(windows)]
    if xtra_stretch::helper() { return; }
    let started = std::time::SystemTime::now(); // repakxtra: the start sweeps never touch a file this run wrote
    let context = tauri::generate_context!();
    xtra_updater::hold_timed_start(&context.config().identifier); // repakxtra: before the check below, which a copy opened again would win
    // repakxtra: a second start only hands its arguments (a link) to the open copy, which the single-instance plugin does
    // inside build(), before any window. Nothing below may run first: it would empty the open copy's log, point the link
    // scheme at this exe, and sweep work folders the open copy is using.
    if xtra_identity::copy_running(&context.config().identifier) {
        xtra_identity::started(); // repakxtra: an open copy that hangs holds this one, and must not hold every start after it
        let _ = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|_, _, _| {})).build(context);
        return; // the open copy was still starting (no window to hand the link to yet): this start ends here
    }
    // repakxtra: an update cut off part way is finished or undone before anything loads or runs the app's files, and a
    // start while one is copying ends here (the update starts the app itself once it is done)
    let me = std::env::current_exe().ok(); // before a recovery can rename it
    xtra_zip_move::capture(); // repakxtra: reads the old updater's record before anything can change it
    let recovered = match xtra_updater::recover_killed_update() {
        xtra_updater::Recovery::Busy => return,
        xtra_updater::Recovery::Restart(_) => {
            // the previous exe is back under this name: it starts instead of this one (the new version's code)
            if let Some(exe) = me { let _ = std::process::Command::new(exe).spawn(); }
            return;
        }
        xtra_updater::Recovery::Done(done) => Some(done),
        xtra_updater::Recovery::Nothing => None,
    };
    // repakxtra: a zip copy the app has moved away from opens the installed copy instead, with its arguments (a link)
    if let Some(installed) = xtra_migrate::moved_to() {
        if std::process::Command::new(installed).args(std::env::args_os().skip(1)).spawn().is_ok() { return; }
    }
    xtra_vfx::tune_dotnet_gc(); // repakxtra: before UAssetTool loads, while no other thread runs
    let moved = xtra_datadir::move_out(); // repakxtra: its data out of Repak X's folder, before anything reads it
    xtra_identity::carry_over_webview_storage(); // repakxtra: before the window opens
    xtra_cleanup::on_start(); // repakxtra: Settings > Storage sections marked to clear at the next start
    xtra_vfx::retire_stale_vfx(); // repakxtra: stale VFX caches renamed out of use before any command can pick one
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            // Cleanup old uassettool folder from previous versions
            let old_uassettool_dir = exe_dir.join("uassettool");
            if old_uassettool_dir.is_dir() {
                if let Err(e) = std::fs::remove_dir_all(&old_uassettool_dir) {
                    eprintln!("Failed to remove old uassettool folder {:?}: {}", old_uassettool_dir, e);
                } else {
                    println!("Successfully removed old uassettool folder");
                }
            }

            let log_dir = exe_dir.join("Logs");
            if let Err(e) = std::fs::create_dir_all(&log_dir) {
                eprintln!("Failed to create log directory {:?}: {}", log_dir, e);
            } else {
                let startup_log = log_dir.join("startup.log");
                let _ = std::fs::write(
                    &startup_log,
                    format!(
                        "RepakX (Tauri) startup at {:?}\n",
                        std::time::SystemTime::now()
                    ),
                );
            }
        }
    }

    setup_logging();
    info!("Starting RepakX v{}", env!("CARGO_PKG_VERSION"));
    if let Some(line) = moved { info!("{line}") } // repakxtra

    // Register protocol handler for portable app support (self-healing registry)
    if let Err(e) = register_protocol_handler() {
        warn!("Failed to register the {}:// protocol handler: {}", xtra_role::SCHEME, e);
    }

    // Initialize character data cache on startup
    info!("Initializing character data cache...");
    character_data::refresh_cache();

    xtra_updater::make_way(&context.config().identifier); // repakxtra: a copy opened meanwhile saves as it closes, then it is read
    let state = Arc::new(Mutex::new(load_state()));
    xtra_launch::recover(&state.lock().unwrap().game_path);
    { let s = state.lock().unwrap(); xtra_lock::settings(s.bypass_game_running_lock, s.galacta_mode); xtra_lock::mods(s.game_path.clone()); xtra_switches::set_fast(s.fast_scans); xtra_switches::set_fallback(s.tool_fallback); } // repakxtra
    xtra_scan_native::at_start(); // repakxtra: once the settings say whether it is on, and before any command can read what it saved
    std::thread::spawn(|| { xtra_vfx::sweep_work_dirs(); xtra_previews::sweep_stale_work(); xtra_uat_cli::sweep_listings() }); // repakxtra: work folders an app closed mid-check left in %TEMP%, retired caches. After at_start, which goes over the same listings

    // Initialize UAssetToolkit global singleton on startup
    // This starts the UAssetTool process once and keeps it alive for the app lifetime
    // repakxtra: loads the .NET toolkit beside the window opening instead of before it (first callers wait on its OnceLock)
    // With the native routes first it starts when something needs it, and the library it brings is fetched here instead
    if xtra_native_route::enabled() { std::thread::spawn(xtra_oodle::ensure); } else { std::thread::spawn(|| {
        info!("Initializing UAssetToolkit global singleton...");
        if let Err(e) = uasset_toolkit::init_global_toolkit() {
            warn!(
                "Failed to initialize UAssetToolkit singleton: {} - detection features may be slower",
                e
            );
        } else {
            info!("UAssetToolkit global singleton initialized successfully");
        }
    }); }

    // repakxtra: last launch's mod details come back before the window opens and asks for them (entries computed meanwhile win), then changes are saved every 15 s
    let details_state = state.clone();
    std::thread::spawn(move || {
        saved_details(&details_state);
        let mut gone_before = std::collections::HashSet::new();
        for turn in 0u32.. {
            std::thread::sleep(std::time::Duration::from_secs(15));
            // repakxtra: entries of files gone at two of these checks in a row leave memory (adopt_moved_details had that
            // long to give them to a renamed mod); the disk check runs without the lock
            // Never while the mods folder itself is out of reach (a drive dropped out): every entry would look gone.
            let changed = xtra_details_cache::take_mods_changed();
            let dirty = xtra_details_cache::take_dirty();
            let look = xtra_details_cache::looks(changed, !gone_before.is_empty(), turn);
            if !look && !dirty {
                continue;
            }
            let (keys, root): (Vec<PathBuf>, PathBuf) = {
                let st = details_state.lock().unwrap();
                (if look { st.mod_details_cache.keys().cloned().collect() } else { Vec::new() }, st.game_path.clone())
            };
            let reachable = root.is_dir();
            if changed && !reachable {
                xtra_details_cache::mods_changed(); // looked at once it is back
            }
            let gone: std::collections::HashSet<PathBuf> = if reachable { keys.into_iter().filter(|p| !p.exists()).collect() } else { Default::default() };
            let stale: Vec<&PathBuf> = gone.intersection(&gone_before).collect();
            let mut removed = false;
            if !stale.is_empty() {
                let mut st = details_state.lock().unwrap();
                for p in stale.into_iter().filter(|p| !p.exists()) {
                    removed |= st.mod_details_cache.remove(p).is_some(); // looked at again: a mod back meanwhile keeps its fresh entry
                }
            }
            gone_before = gone;
            if dirty || removed {
                let snapshot = details_state.lock().unwrap().mod_details_cache.clone();
                xtra_details_cache::save(&snapshot, reachable);
            }
        }
    });
    let watcher_state = WatcherState {
        watcher: Mutex::new(None),
    };
    let crash_state = CrashMonitorState {
        game_start_time: Mutex::new(None),
        last_checked_crash: Mutex::new(None),
    };
    // Initialize Discord Rich Presence manager
    let discord_manager = discord_presence::create_discord_manager();

    // Check saved state to see if DRP should be enabled.
    // The IPC handshake (`connect()`) does a blocking pipe read with no timeout,
    // and Discord can delay/throttle that response (e.g. after rapid reconnects),
    // so this runs on its own thread instead of the startup path - otherwise a
    // slow handshake would delay the main window from ever appearing.
    {
        let state_guard = state.lock().unwrap();
        if state_guard.enable_drp {
            let discord_manager = discord_manager.clone();
            let accent_color = state_guard.accent_color.clone();
            std::thread::spawn(move || {
                if let Err(e) = discord_manager.connect() {
                    // Discord not running is the usual cause and is harmless,
                    // so this stays a warning rather than an error.
                    ui_log::warn("Discord", format!("Rich Presence unavailable: {}", e));
                } else {
                    ui_log::debug("Discord", "Rich Presence connected");

                    // Apply saved theme
                    discord_manager.set_theme(accent_color.as_str());

                    // Set initial activity
                    if let Err(e) = discord_manager.set_idle() {
                        ui_log::warn(
                            "Discord",
                            format!("Could not set Rich Presence status: {}", e),
                        );
                    }
                }
            });
        }
    }

    let discord_state = DiscordState {
        manager: discord_manager,
    };
    #[cfg(target_os = "linux")]
    {
        // Tauri and NVIDIA don't mix, due to Webkit compositing and DMABUF renderer issues so this env fixes that
        std::env::set_var("__NV_DISABLE_EXPLICIT_SYNC", "1");
    }
    xtra_updater::prepared(); // repakxtra
    xtra_opacity::start(state.lock().unwrap().window_opacity); // repakxtra: before the main window is made
    tauri::Builder::default()
        .manage(state)
        .manage(watcher_state)
        .manage(crash_state)
        .manage(discord_state)
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // This closure is called when a second instance is launched
            // `args` contains command line arguments including the deep-link URL
            // repakxtra: links can carry a Claim role state, so the log keeps each argument only up to its query
            let shown: Vec<&str> = args.iter().map(|a| a.split('?').next().unwrap_or("")).collect();
            info!("Single instance callback triggered with args: {:?}", shown);
            // repakxtra: off the window thread, which this callback runs on (it walks ~mods)
            let handle = app.clone();
            std::thread::spawn(move || xtra_project::on_open(&handle));

            // Focus the main window
            if let Some(window) = app.get_webview_window("main") {
                if xtra_zip_move::keeps_running() { xtra_zip_move::closed(false); let _ = window.show(); } // repakxtra: closed during the move, it only hid
                let _ = window.set_focus();
                let _ = window.unminimize();
            }

            // Check if args contains a repakxtra:// URL
            for arg in args.iter() {
                if arg.starts_with(&format!("{}://", xtra_role::SCHEME)) {
                    info!("Received deep link from second instance: {}", arg.split('?').next().unwrap_or(""));
                    handle_deep_link_url(arg, app);
                }
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(xtra_opacity::plugin()) // repakxtra: each window opens at the saved Window opacity
        .setup(move |app| {
            // Wire the drawer's log bus before anything else in setup runs, so
            // the startup checks below are captured instead of emitted into a
            // void. Entries land in a replay buffer until the webview mounts.
            ui_log::init(app.handle().clone());
            xtra_identity::started(); // repakxtra
            if let Some(done) = &recovered { ui_log::warn("Update", done.clone()) } // repakxtra: said once the log can show it
            xtra_zip_move::start(app.handle().clone()); // repakxtra
            emit_session_banner(app);
            if SETTINGS_UNREAD.load(std::sync::atomic::Ordering::Relaxed) { ui_log::error("Startup", UNREAD) }
            // Plugin initialization has established that this is the primary instance. Secondary opens must not sweep live work.
            let mods = app.state::<Arc<Mutex<AppState>>>().lock().unwrap().game_path.clone();
            if let Some(paks) = crate::xtra_broken::paks_dir(&mods).filter(|_| !crate::xtra_native_route::enabled() && !crate::is_game_process_running()) { tauri::async_runtime::spawn(async move { crate::xtra_ko::ready_converter(&paks).await }); } // repakxtra: a KO preview's read at launch takes the readied library too
            std::thread::spawn(move || {
                // first: a cut-short swap's files may still sit in a staging folder the sweep removes
                let (said, waits) = crate::xtra_journal::recover(&mods);
                for s in said {
                    ui_log::warn("Mods", s);
                }
                // repakxtra: after the recovery, which may move mod files. The sweeps below only tidy ~mods and the app's own folders, which the game-only mount never reads
                let paks = mods.parent().map(Path::to_path_buf);
                std::thread::spawn(move || crate::xtra_previews::warm_reader_at_start(paks));
                crate::xtra_trash::purge_expired(); // after the recovery: what it puts back can be older than that
                // one that waits for the game to close needs its staging folder at the next start
                if !waits { crate::xtra_bundle::sweep_staging(&mods, started); }
                crate::xtra_snapshot::sweep_staging(started);
            });
            crate::xtra_kit::sweep(&crate::xtra_kit::kit_dir()); // repakxtra: what a kit install stopped half way left
            xtra_project::on_open(app.handle());
            xtra_buildmark::tint_window_icon(app); // repakxtra: green (test) or amber (dev) taskbar icon

            #[cfg(any(windows, target_os = "linux"))]
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                if let Err(e) = app.deep_link().register(xtra_role::SCHEME) {
                    warn!("Failed to register {}:// protocol: {}", xtra_role::SCHEME, e);
                } else {
                    info!("Successfully registered {}:// protocol handler", xtra_role::SCHEME);
                }
            }

            let app_handle = app.handle().clone();
            app.listen("deep-link://new-url", move |event| {
                let payload = event.payload();
                info!("Received deep link URL: {}", payload.split('?').next().unwrap_or("")); // repakxtra: no query (a Claim role state)
                handle_deep_link_url(payload, &app_handle);
            });

            // ============================================================
            // COLD START DEEP LINK HANDLING
            // ============================================================
            // When the app is launched via repakx:// protocol (not already running),
            // the URL is passed as a command-line argument, not as an event.
            // We need to check for it here and emit the event to the frontend.
            //
            // Note: We use a small delay to ensure the frontend is ready to receive events.
            // ============================================================
            let startup_app_handle = app.handle().clone();
            std::thread::spawn(move || {
                // Wait for the frontend to be ready
                std::thread::sleep(std::time::Duration::from_millis(1000));

                // Check command-line arguments for repakx:// URL
                let args: Vec<String> = std::env::args().collect();
                info!("Startup command-line args: {:?}", args.iter().map(|a| a.split('?').next().unwrap_or("")).collect::<Vec<_>>()); // repakxtra: no query

                for arg in args.iter().skip(1) {
                    // Skip the exe path itself
                    if arg.starts_with(&format!("{}://", xtra_role::SCHEME)) {
                        info!("Found cold-start deep link URL: {}", arg.split('?').next().unwrap_or("")); // repakxtra: no query
                        handle_deep_link_url(arg, &startup_app_handle);
                        break; // Only process the first link
                    }
                }
            });

            // Check for character database updates in the background, throttled
            // to once per day so we don't hit GitHub on every launch.
            let char_update_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Some(new_count) = character_data::check_for_update_on_launch().await {
                    let _ = char_update_handle.emit("character_data_updated", new_count);
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            xtra_parse_guard::unreadable_mods, // repakxtra
            xtra_trash::restore_trashed_mods,
            xtra_trash::list_trashed_mods,
            xtra_dupes::xtra_find_duplicates, // repakxtra
            xtra_unpacked::forget_unpacked_archives, // repakxtra
            xtra_trash::empty_trashed_mods,
            xtra_previews::list_mod_previews, xtra_previews::delete_loadout_previews, xtra_previews::warm_preview_reader,
            xtra_previews::list_preview_files, // repakxtra: pictures load as files (asset protocol)
            xtra_viewer::get_viewer_file, xtra_viewer::viewer_state, xtra_viewer::viewer_any, xtra_viewer::generate_mod_viewer, xtra_viewer::prepare_mod_viewer, xtra_viewer::generate_default_viewer, xtra_viewer::run_texcheck, // repakxtra: Rotate in 3D, texture check
            xtra_soundmerge::sound_merge_plan, xtra_soundmerge::sound_merge_play, xtra_soundmerge::sound_merge_make, xtra_soundmerge::sound_merge_info, xtra_soundmerge::sound_merge_cleanup, xtra_soundmerge::sound_merge_done, xtra_soundmerge::sound_bank_clashes, // repakxtra: Merge sounds, and the toast that offers it
            xtra_sounds::sounds_installed,
            xtra_sounds::sounds_state, xtra_sounds::sounds_saved, xtra_sounds::sounds_set, xtra_sounds::sounds_clear, xtra_sounds::sounds_get, xtra_sounds::sounds_source, xtra_sounds::sounds_edit, xtra_sounds::sounds_match, xtra_shader_cache::xtra_clear_shader_cache, xtra_sounds::sounds_read, xtra_sounds::sounds_folder, xtra_sounds::sounds_original, xtra_sounds::sounds_make, // repakxtra: Sounds tab
            xtra_previews::get_preview_covers,
            xtra_previews::generate_mod_previews,
            xtra_previews::previews_available, // repakxtra: hide Generate where there is no generator
            xtra_kit::preview_kit_status, // repakxtra: preview kit in Setup
            xtra_kit::preview_kit_latest,
            xtra_kit::preview_kit_install,
            xtra_kit::preview_kit_check_file, // repakxtra: the confirm before a kit from a file
            xtra_kit::preview_kit_remove,
            xtra_kit::preview_kit_set_blender,
            xtra_storage::xtra_storage_snapshot_write,
            xtra_storage::xtra_storage_snapshot_read,
            xtra_storage::xtra_storage_backup_write,
            xtra_buildmark::xtra_buildmark_tint,
            xtra_opacity::xtra_window_opacity, // repakxtra: Window opacity, while the slider moves
            xtra_updater::xtra_started_ok, // repakxtra: an update keeps its rollback until this
            xtra_repair::xtra_check_app_files, // repakxtra: Settings > Check app files
            xtra_repair::xtra_repair_app_files,
            xtra_export::export_loadout_zip, // repakxtra: export a loadout as a zip
            xtra_shortcut::shortcut_status, // repakxtra: desktop shortcut
            xtra_shortcut::shortcut_create,
            xtra_identity::xtra_upstream_running, // repakxtra: beside Repak X
            xtra_crash::xtra_newest_crash, // repakxtra: setup report
            xtra_crash::xtra_crash_by_id, // repakxtra: Crash suspects
            xtra_crash::xtra_recent_crashes, // repakxtra: setup report crash list
            xtra_crash::xtra_mods_on_at, // repakxtra: the mods on when a crash happened
            xtra_crash::xtra_mods_on_at_each, // repakxtra: the same for the crash list
            xtra_vfx::xtra_scan_release, // repakxtra: the command line's memory back when the checks end
            xtra_crash::xtra_crash_suspects, // repakxtra: crash suspects
            xtra_crash::xtra_crash_tiers, // repakxtra: crash suspects by asset, skin and hero
            xtra_crash::xtra_crash_holders, // repakxtra: the mods holding each of several crashed assets
            xtra_crash_log::xtra_crash_log_summary, // repakxtra: Settings > Crash reports, what the game's log says
            xtra_crash_log::xtra_crash_log_text, // repakxtra: Settings > Crash reports, Copy log and Save log
            xtra_game::xtra_game_update_check, xtra_game::xtra_game_update_seen, // repakxtra: game update notice
            xtra_role::xtra_role_claim_start, xtra_role::xtra_role_ready, // repakxtra: Claim role
            xtra_broken::xtra_broken_mods, // repakxtra: broken mods
            xtra_never_touch::xtra_vfx_never_touch, // repakxtra: Blueprint, screen shake, and FOV slider mods the Mod Updater never touches
            xtra_broken::xtra_vfx_no_update, // repakxtra: Nothing to update stops the Needs VFX update flag
            xtra_activity::xtra_activity_record, // repakxtra: What changed?
            xtra_activity::xtra_crash_timeline,
            xtra_activity::xtra_recent_activity,
            xtra_broken::xtra_vfx_outcome, // repakxtra: the Mod Updater's Failed or Waiting outcome, kept
            xtra_broken::xtra_vfx_outcomes,
            xtra_broken::xtra_scan_forget, // repakxtra: the Mod Updater's Scan checks the ticked mods fresh
            xtra_vfx_check::xtra_vfx_check, // repakxtra: Check for VFX update
            xtra_vfx_check::xtra_vfx_can_pack_ahead,
            xtra_switches::xtra_own_code,
            xtra_scan_native::xtra_scan_native,
            xtra_scan_native::xtra_drop_verdicts, // repakxtra
            xtra_scan_native::xtra_drop_stop, // repakxtra
            xtra_vfx_check::xtra_vfx_check_scan, // repakxtra: the same check in the background, for the date's blind spot
            xtra_layout::xtra_layout_scan, // repakxtra: Blueprint mods compared with the game's classes, in the background
            xtra_mesh::xtra_mesh_scan, // repakxtra: mesh mods against the game's rebuilt skeletons, in the background
            xtra_ko::xtra_ko_heroes, xtra_ko::xtra_ko_load, xtra_ko::xtra_ko_file, xtra_ko::xtra_ko_stage, xtra_ko::xtra_ko_export, xtra_ko::xtra_ko_mod, xtra_ko::xtra_ko_is_mod, xtra_preview_ko::xtra_ko_read, xtra_ko::xtra_ko_ready, xtra_ko::xtra_ko_mod_hero, xtra_ko::xtra_ko_save_preview, xtra_ko::xtra_ko_preview_fresh, // repakxtra: KO Editor
            xtra_ko::xtra_ko_portrait, xtra_ko::xtra_ko_hero_portrait, // repakxtra: hero logos in the installer and KO editor
            xtra_vfx::xtra_vfx_dirs, // repakxtra: VFX Updater
            xtra_vfx::xtra_vfx_run_done, // repakxtra: VFX Updater
            xtra_vfx::xtra_vfx_warm, // repakxtra: VFX Updater
            xtra_vfx::xtra_tool_warm, // repakxtra: the same for the Galacta converter
            xtra_vfx::xtra_vfx_detect,
            xtra_vfx::xtra_vfx_place,
            xtra_vfx::xtra_vfx_ready,
            xtra_vfx::xtra_vfx_turn_off, // repakxtra
            xtra_vfx::xtra_vfx_turn_on, // repakxtra: the Mod Updater's own switch on, through its door
            xtra_safe_off::xtra_safe_off_allow, // repakxtra
            xtra_safe_off::xtra_safe_off_kept, // repakxtra
            xtra_usmap_diff::xtra_layout_moves, // repakxtra
            xtra_tables::xtra_vfx_merge_tables, // repakxtra
            xtra_vfx::xtra_vfx_classes, // repakxtra
            xtra_vfx::xtra_vfx_trashed_originals, // repakxtra
            xtra_vfx::xtra_vfx_pak_half, // repakxtra
            xtra_stamp::xtra_vfx_stamp, // repakxtra
            xtra_stamp::xtra_made_mods, // repakxtra: the Updated tag
            xtra_mi_layout::xtra_vfx_verify, // repakxtra
            xtra_mi_layout::xtra_vfx_mod_json, // repakxtra
            xtra_carry::xtra_vfx_read_edits,
            xtra_carry::xtra_vfx_carry,
            xtra_vfx_engine::xtra_vfx_engine_start,
            xtra_vfx_engine::xtra_vfx_engine_take,
            xtra_vfx_engine::xtra_vfx_engine_stop,
            xtra_container_write::xtra_vfx_native_write,
            xtra_container_write::xtra_vfx_native_pack,
            xtra_vfx_inventory::xtra_vfx_check_bundle,
            xtra_vfx_names::xtra_vfx_names,
            xtra_moved_textures::xtra_moved_count,
            xtra_moved_textures::xtra_moved_relink,
            xtra_vfx_names::xtra_vfx_snapshot,
            xtra_vfx_names::xtra_vfx_installed_as,
            xtra_vfx_names::xtra_vfx_put_in,
            xtra_vfx_names::xtra_vfx_verify_names,
            xtra_vfx_names::xtra_vfx_export,
            xtra_vfx::xtra_game_build,
            xtra_vfx::xtra_vfx_mods,
            xtra_vfx::xtra_vfx_missing,
            xtra_vfx::xtra_niagara_mods, // repakxtra: setup report
            xtra_builtins::xtra_builtins_list, // repakxtra: built-in mods
            xtra_builtins::xtra_builtins_notice,
            xtra_builtins::xtra_builtins_set,
            xtra_builtins::xtra_builtins_refresh,
            xtra_vfx::xtra_vfx_claim,
            xtra_vfx::xtra_vfx_release,
            xtra_vfx::xtra_vfx_page_loaded,
            xtra_vfx::xtra_vfx_active,
            xtra_vfx::xtra_vfx_lock,
            xtra_vfx::xtra_scan_stopped,
            xtra_vfx::xtra_scan_hold, // repakxtra: the header's Pause and Cancel for the mod checks
            xtra_lock::xtra_lock_status, // repakxtra: the game lock's hint for the interface
            xtra_toggle::xtra_toggle_mods, // repakxtra: loadouts and batches switch whole or not at all
            xtra_encrypt::xtra_mod_encrypted, // repakxtra: Season 11, the Mod Updater decrypts
            xtra_encrypt::xtra_decrypt_mod,
            xtra_encrypt::xtra_encrypt_staged,
            xtra_galacta::xtra_galacta_list, // repakxtra
            xtra_galacta::xtra_galacta_make,
            xtra_galacta::xtra_galacta_portraits_get,
            xtra_galacta::xtra_galacta_portraits_set,
            xtra_vfx::xtra_vfx_stale,
            xtra_vfx::xtra_vfx_source,
            xtra_niagara::xtra_vfx_niagara,
            xtra_builtins::xtra_skin_table_hero,
            xtra_niagara::xtra_vfx_layout_scan,
            xtra_niagara::xtra_vfx_old_layout,
            xtra_mi_layout::xtra_vfx_relayout, // repakxtra: materials in an older property layout
            xtra_niagara::xtra_usmap_waiting, // repakxtra: checks again once the USMAP of this game build is out
            xtra_broken::xtra_vfx_usmap_wait, // repakxtra: a VFX update waits only when the patch changed its files
            xtra_nexus::xtra_nexus_sources, // repakxtra: Nexus source
            xtra_nexus::xtra_nexus_downloads, // repakxtra: Nexus downloads still in Downloads, for the one-time scan
            xtra_nexus::xtra_install_paks, // repakxtra: the paks an install puts in place, for loadouts made at install
            xtra_previews::get_preview_emotes, // repakxtra: emote sounds over animation previews
            xtra_previews::get_preview_audio,
            xtra_offfiles::xtra_stage_off_files, // repakxtra: .pak.off files
            xtra_kit::preview_kit_install_blender, // repakxtra: Blender with winget
            xtra_previews::previews_doctor, // repakxtra: can this PC make previews
            xtra_previews::cancel_mod_previews,
            xtra_previews::save_preview_draw_bytes,
            xtra_capture::capture_game_status, // repakxtra: capture preview in game
            xtra_capture::capture_game_now,
            xtra_capture::capture_game_hotkey,
            xtra_capture::capture_game_cancel,
            xtra_setup::setup_bypass_status, // repakxtra: Setup panel
            xtra_cleanup::xtra_storage_sections, xtra_cleanup::xtra_storage_clear, xtra_cleanup::xtra_storage_clear_at_start, // repakxtra
            xtra_why::xtra_why_mod, // repakxtra
            xtra_why::xtra_why_overrides, // repakxtra
            xtra_why::xtra_load_order, // repakxtra
            xtra_safety::xtra_safety_plugins, xtra_safety::xtra_safety_remove_plugin, xtra_safety::xtra_safety_mods, // repakxtra
            xtra_snapshot::snapshot_list, xtra_snapshot::snapshot_estimate, xtra_snapshot::snapshot_create, xtra_snapshot::snapshot_import, xtra_snapshot::snapshot_export, xtra_snapshot::snapshot_missing, xtra_snapshot::snapshot_restore, xtra_snapshot_app::snapshot_restore_app, xtra_snapshot::snapshot_delete, // repakxtra
            xtra_setup::setup_bypass,
            xtra_setup::setup_galacta_status,
            xtra_setup::setup_galacta_install,
            xtra_setup::setup_needs_galacta, // repakxtra: Galacta Mode's next step
            get_game_path,
            set_game_path,
            auto_detect_game_path,
            xtra_installs::xtra_game_installs, // repakxtra
            xtra_fingerprints::xtra_other_install_keys, // repakxtra
            start_file_watcher,
            get_pak_files,
            get_pak_files_in_folder,
            merge_command::merge_mods_for_hybrid,
            parse_dropped_files,
            install_mods,
            quick_organize,
            get_last_seen_version,
            set_last_seen_version,
            delete_mod,
            update_mod,
            xtra_copy::xtra_file_stamp,
            rename_mod,
            open_in_explorer,
            copy_to_clipboard,
            create_folder,
            get_folders,
            get_root_folder_info,
            update_folder,
            delete_folder,
            rename_folder,
            move_folder,
            assign_mod_to_folder,
            xtra_tags::change_mod_tags,
            add_custom_tag,
            remove_custom_tag,
            get_all_tags,
            add_tag_to_catalog,
            delete_tags_from_all_mods,
            xtra_tags::restore_deleted_tags,
            toggle_mod,
            find_project_galacta_in_paks,
            quick_organize_locked,
            check_game_running,
            launch_game,
            #[cfg(windows)]
            xtra_stretch::stretch_modes,
            #[cfg(windows)]
            xtra_stretch::cancel_stretch,
            skip_launcher_patch,
            get_skip_launcher_status,
            get_sig_bypasser_status,
            toggle_sig_bypasser,
            recompress_mods,
            get_app_version,
            check_for_updates,
            download_update,
            apply_update,
            get_auto_update_enabled,
            set_auto_update_enabled,
            cancel_update_download,
            monitor_game_for_crashes,
            check_for_previous_crash,
            get_crash_history,
            get_total_crashes,
            clear_crash_logs,
            dismiss_crash_dialog,
            get_crash_log_path,
            get_mod_details,
            get_cached_mod_details, // repakxtra: the warm part of a start's details in one call
            set_mod_priority,
            check_mod_clashes,
            get_asset_explorer_index,
            check_single_mod_conflicts,
            extract_pak_to_destination,
            extract_mod_assets,
            // Character data commands
            get_character_data,
            get_character_by_skin_id,
            update_character_data_from_github,
            cancel_character_update,
            identify_mod_character,
            get_character_data_path,
            refresh_character_cache,
            // Log drawer
            ui_log::get_ui_log_backlog,
            ui_log::get_app_log_path,
            ui_log::export_ui_logs,
            // Discord Rich Presence commands
            discord_connect,
            discord_disconnect,
            discord_is_connected,
            discord_set_status,
            discord_clear_activity,
            discord_set_theme,
            discord_get_theme,
            // App Settings
            get_accent_presets,
            get_app_settings,
            save_app_settings,
            // Parallel processing
            set_parallel_processing,
            get_parallel_processing,
            // VFX Updater commands
            vfx_updater::vfx_start_session,
            vfx_updater::vfx_stop_session,
            vfx_updater::vfx_extract_mod_assets,
            vfx_updater::vfx_convert_uassets_to_json,
            vfx_updater::vfx_recover_raw_materials,
            vfx_updater::vfx_extract_vanilla_assets,
            vfx_updater::vfx_convert_json_to_uassets,
            vfx_updater::vfx_pack_to_iostore,
            vfx_updater::vfx_detect_asset_class,
            vfx_updater::vfx_get_temp_dir,
            vfx_updater::vfx_create_step_directory,
            vfx_updater::vfx_create_pipeline_directories,
            vfx_updater::vfx_cleanup_temp_directories,
            vfx_updater::vfx_cleanup_pipeline,
            vfx_updater::vfx_get_uasset_tool_path,
            vfx_updater::vfx_get_asset_classes,
            vfx_updater::vfx_is_updatable_class,
            vfx_updater::vfx_copy_uasset_files,
            vfx_updater::vfx_read_json_file,
            vfx_updater::vfx_write_json_file,
            vfx_updater::vfx_list_json_files,
            vfx_updater::vfx_get_settings,
            vfx_updater::vfx_save_settings,
            vfx_updater::vfx_check_usmap_update,
            vfx_updater::vfx_usmap_exists,
            hero_assets::sync_hero_images,
            hero_assets::get_hero_image_ids,
            hero_assets::get_hero_image,
            hero_assets::get_hero_cache_dir,
            xtra_zip_move::xtra_zip_move_status,
            xtra_zip_move::xtra_zip_move_restart,
            xtra_zip_move::xtra_zip_move_dismiss
        ])
        .on_window_event(|window, event| {
            // When the main window is closed, also close any auxiliary
            // windows (e.g. the VFX Updater) so the app exits cleanly.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // repakxtra: the move to the installed app goes on with its window hidden, then restarts
                if window.label() == "main" && xtra_zip_move::keeps_running() {
                    api.prevent_close();
                    xtra_zip_move::closed(true);
                    let _ = window.hide();
                    // a move that failed while this hid has nothing left to show: end as the close asked
                    if !xtra_zip_move::keeps_running() { let _ = window.close(); } // the usual close, which waits for a mod change
                    return;
                }
                if window.label() == "main" {
                    // repakxtra: a mod going in is finished and saved first
                    let waits = xtra_vfx::close_waits(window);
                    if waits { api.prevent_close(); }
                    let app = window.app_handle();
                    for (label, other) in app.webview_windows() {
                        if label != "main" {
                            let _ = other.close();
                        }
                    }
                }
            }
        })
        .build(context)
        .expect("error while running tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                crate::xtra_previews::stop_kept(false); // repakxtra: the preview helpers kept warm end with the app
                crate::xtra_activity::flush(); // repakxtra: What changed? keeps the last change made before closing
                // Ensure Discord RPC is disconnected on exit
                let discord_state = app_handle.state::<DiscordState>();
                if discord_state.manager.is_connected() {
                    info!("App exiting, disconnecting Discord RPC...");
                    let _ = discord_state.manager.disconnect();
                }
            }
        });
}
