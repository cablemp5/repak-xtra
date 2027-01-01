use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io};

use log::{debug, info, trace};
use regex_lite::Regex;

// Use the runtime character_data module instead of compile-time embedded data
use crate::character_data;

static SKIN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Matches patterns like 1033/1033503 or 1033\1033503 (forward or backslash)
    Regex::new(r"[0-9]{4}[/\\][0-9]{7}").unwrap()
});

// Regex to extract just the character ID (4 digits) from paths like /Characters/1021/ or /Hero_ST/1048/
// Also matches directory mod paths like Marvel/Characters/1065/... (without leading slash)
static CHAR_ID_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:Characters|Hero_ST|Hero)[/\\](\d{4})").unwrap());

// Regex to extract character ID from filenames (e.g., bnk_vo_1044001.bnk -> 1044)
// More strict pattern: requires the 7-digit skin ID to start with valid character ID range (10xx)
// This avoids false positives from random 7-digit numbers in filenames
static FILENAME_CHAR_ID_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Matches patterns like _1044001, vo_1044001, where 1044 is a character ID in 10xx range
    Regex::new(r"[_/](10\d\d)(\d{3})").unwrap()
});

/// Result of mod characteristics detection, includes mod type and detected heroes
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModCharacteristics {
    pub mod_type: String,
    pub heroes: Vec<String>,
    /// Character name for display (e.g., "Blade" or "Hawkeye - Default")
    /// Empty if no specific character or multiple characters
    pub character_name: String,
    /// Pure mod category (e.g., "Audio", "Mesh", "VFX")
    /// Without character name prefix
    pub category: String,
    /// Additional categories that can appear alongside the main category
    /// e.g., Blueprint, Text - these are additive and don't override the main category
    pub additional_categories: Vec<String>,
    /// 4-digit character ID (e.g., "1011" for Hulk)
    /// Empty if no character or multiple characters detected
    pub character_id: String,
}

impl ModCharacteristics {
    /// Format the mod type with hero info for display
    #[allow(dead_code)]
    pub fn display_type(&self) -> String {
        if self.heroes.is_empty() {
            self.mod_type.clone()
        } else if self.heroes.len() == 1 {
            format!("{} ({})", self.heroes[0], self.mod_type)
        } else {
            format!(
                "Multiple Heroes ({}) ({})",
                self.heroes.len(),
                self.mod_type
            )
        }
    }
}

pub fn collect_files(paths: &mut Vec<PathBuf>, dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(paths, &path)?;
        } else {
            paths.push(entry.path());
        }
    }
    Ok(())
}

pub enum ModType {
    Default(String),
    Custom(String),
}

/// Get character/skin info from file path using runtime character data cache
/// This uses the updated data from roaming folder, not the compile-time embedded data
pub fn get_character_mod_skin(file: &str) -> Option<ModType> {
    let skin_id_match = SKIN_REGEX.captures(file);
    if let Some(caps) = skin_id_match {
        let full_match = caps[0].to_string();
        // Called once per asset path inside the scan loop, so everything in this
        // function is trace!: at info! a single mod produced one line per file,
        // and the logger's global lock made that the scan's bottleneck.
        trace!("SKIN_REGEX matched: {} in file: {}", full_match, file);
        // Extract just the 7-digit skin ID (skip the "1234/" or "1234\" prefix)
        // The match is like "1033/1033503" or "1033\1033503", we want the last 7 digits
        let skin_id = &full_match[full_match.len() - 7..];

        // Use the runtime character data lookup
        if let Some(skin) = character_data::get_character_by_skin_id(skin_id) {
            trace!("Found skin in database: {} - {}", skin.name, skin.skin_name);
            if skin.skin_name == "Default" {
                return Some(ModType::Default(format!(
                    "{} - {}",
                    &skin.name, &skin.skin_name
                )));
            }
            return Some(ModType::Custom(format!(
                "{} - {}",
                &skin.name, &skin.skin_name
            )));
        } else {
            trace!("Skin ID {} not found in database", skin_id);
        }
        None
    } else {
        // No match is the norm for nearly every file in a pak, so this was by far
        // the highest-volume line in the app. Guarded so the truncation work is
        // skipped entirely when trace is off, and cut on a char boundary:
        // `&file[..100]` panics when byte 100 lands mid-character.
        if log::log_enabled!(log::Level::Trace) {
            let cut = file
                .char_indices()
                .nth(100)
                .map(|(i, _)| i)
                .unwrap_or(file.len());
            trace!("SKIN_REGEX did not match file: {}", &file[..cut]);
        }
        None
    }
}
/// Get detailed mod characteristics including mod type and all detected heroes
pub fn get_pak_characteristics_detailed(mod_contents: Vec<String>) -> ModCharacteristics {
    classify_files(&mod_contents)
}

pub(crate) fn classify_files(mod_contents: &[String]) -> ModCharacteristics {
    let mut fallback: Option<String> = None;

    // Track what content types we find
    let mut has_skeletal_mesh = false;
    let mut has_static_mesh = false;
    let mut has_texture = false;
    let mut has_material = false;
    let mut has_audio = false;
    let mut has_movies = false;
    let mut has_ui = false;
    let mut has_blueprint = false;
    let mut has_text = false;
    let mut character_name: Option<String> = None; // Full skin-specific name (e.g., "Hawkeye - Default")
    let mut hero_names: HashSet<String> = HashSet::new(); // All detected hero names
    let mut detected_char_id: Option<String> = None; // Track the 4-digit character ID
    let mut has_wbp_galacta = false; // Forces the 4017 (Galacta) icon regardless of other detection

    for file in mod_contents {
        let path = file
            .strip_prefix("Marvel/Content/Marvel/")
            .or_else(|| file.strip_prefix("/Game/Marvel/"))
            .unwrap_or(file);

        let filename = path.rsplit('/').next().unwrap_or("");
        let path_lower = path.to_lowercase();
        let filename_lower = path_lower.rsplit('/').next().unwrap_or("");

        // WBP_Galacta has no numeric hero ID in its path/filename for the
        // regexes below to pick up, so it's special-cased directly by name.
        if filename_lower.contains("wbp_galacta") {
            has_wbp_galacta = true;
        }

        // Check for specific asset types by filename pattern
        // Note: Internal paths may or may not have .uasset extension
        let is_uasset = filename_lower.ends_with(".uasset") || !filename_lower.contains('.');

        if filename_lower.starts_with("sk_") && is_uasset {
            has_skeletal_mesh = true;
        }
        if filename_lower.starts_with("sm_") && is_uasset {
            has_static_mesh = true;
        }
        if filename_lower.starts_with("t_") && is_uasset {
            has_texture = true;
        }

        // VFX: MI_ files in VFX path (e.g. /Game/Marvel/VFX/Materials/...)
        // Check both original file path and stripped path
        if filename_lower.starts_with("mi_")
            && (path_lower.contains("/vfx/")
                || path_lower.starts_with("vfx/"))
        {
            has_material = true;
        }

        // Check path-based categories
        if path_lower.contains("wwiseaudio") {
            has_audio = true;
        }

        // UI: Files in UI folder
        if path_lower.contains("/ui/") || path_lower.starts_with("ui/") {
            has_ui = true;
        }

        // Movies: Files in Movies folder (placeholder - user to research exact criteria)
        if path_lower.contains("/movies/")
            || path_lower.starts_with("movies/")
            || path_lower.ends_with(".bik")
            || path_lower.ends_with(".mp4")
        {
            has_movies = true;
        }

        // Text: StringTable files (localization/text mods)
        if path_lower.contains("/stringtable/") || path_lower.starts_with("stringtable/") {
            has_text = true;
        }

        // Blueprint: Common Blueprint patterns
        // 1. BP_Something (Blueprint prefix)
        // 2. Something_C (Blueprint class suffix)
        // 3. SomethingBP (Blueprint suffix)
        // 4. /Blueprints/ folder path
        if (filename_lower.starts_with("bp_")
            || filename_lower.contains("_c.")
            || filename_lower.contains("bp.")
            || filename_lower.ends_with("bp")
            || path_lower.contains("/blueprints/"))
            && is_uasset
        {
            has_blueprint = true;
        }

        // Try to get skin-specific name from any path containing the skin pattern
        match get_character_mod_skin(path) {
            Some(ModType::Custom(skin)) => {
                trace!("Found custom skin: {} from path: {}", skin, path);
                character_name = Some(skin);
            }
            Some(ModType::Default(name)) => {
                trace!("Found default skin: {} from path: {}", name, path);
                fallback = Some(name);
            }
            None => {
                // No skin-specific match, will use character ID detection below
            }
        }

        // Extract hero names ONLY from primary character folder paths
        // This handles paths like /Characters/1032/, /Hero_ST/1048/, /Hero/1021/
        // We ONLY look at folder structure, NOT filenames, to avoid false positives from shared assets
        let path_matched = CHAR_ID_REGEX
            .captures(file)
            .and_then(|caps| {
                caps.get(1).and_then(|char_id| {
                    let id = char_id.as_str();
                    character_data::get_character_name_from_id(id).map(|name| {
                        trace!(
                            "CHAR_ID_REGEX matched ID {} ({}) in path: {}",
                            id, name, file
                        );
                        hero_names.insert(name);
                        // Store the character ID if this is the first one detected
                        if detected_char_id.is_none() {
                            detected_char_id = Some(id.to_string());
                        }
                        true
                    })
                })
            })
            .unwrap_or(false);

        // Fallback: For audio/UI/texture mods WITHOUT character folders, check filenames
        // ONLY use this when path regex didn't match - prevents false positives from shared texture assets
        // (e.g., T_1018301 texture in a 1048 folder shouldn't count as hero 1018)
        if !path_matched && !filename_lower.starts_with("mi_") {
            if let Some(caps) = FILENAME_CHAR_ID_REGEX.captures(filename) {
                if let Some(char_id) = caps.get(1) {
                    let id = char_id.as_str();
                    if let Some(name) = character_data::get_character_name_from_id(id) {
                        trace!(
                            "FILENAME_CHAR_ID_REGEX matched ID {} ({}) in filename: {}",
                            id, name, filename
                        );
                        hero_names.insert(name);
                        // Store the character ID if this is the first one detected
                        if detected_char_id.is_none() {
                            detected_char_id = Some(id.to_string());
                        }
                    }
                }
            }
        }
    }

    // Force the Galacta (4017) hero icon whenever a WBP_Galacta asset is present,
    // overriding any other hero detected from the same mod.
    if has_wbp_galacta {
        hero_names.clear();
        hero_names.insert("Galacta".to_string());
        detected_char_id = Some("4017".to_string());
    }

    // repakxtra: several heroes named, but every skeletal mesh is one hero's: it is that hero's skin
    if hero_names.len() > 1 {
        let mesh = crate::xtra_classify::mesh_of_one_hero(mod_contents);
        let id = mesh.and_then(|m| CHAR_ID_REGEX.captures(m)).and_then(|c| c.get(1)).map(|m| m.as_str().to_string());
        if let Some((id, name)) = id.and_then(|id| character_data::get_character_name_from_id(&id).map(|n| (id, n))) {
            hero_names = HashSet::from([name]);
            detected_char_id = Some(id);
            // the mesh's own skin, never one another hero's file named
            (character_name, fallback) = match mesh.and_then(|m| get_character_mod_skin(m)) {
                Some(ModType::Custom(skin)) => (Some(skin), None),
                Some(ModType::Default(skin)) => (None, Some(skin)),
                None => (None, None),
            };
        }
    }

    // Convert to sorted Vec for consistent ordering
    let mut heroes: Vec<String> = hero_names.into_iter().collect();
    heroes.sort();

    // One line per mod, replacing what used to be one line per asset path. This
    // is the part that is actually useful when a mod is mis-detected.
    debug!(
        "Scanned {} path(s): heroes={:?} char_id={:?} skin={:?}",
        mod_contents.len(),
        heroes,
        detected_char_id,
        character_name
    );

    // Determine the pure category (without character name)
    // Priority order: Audio/Movies/UI (pure) > Mesh > Static Mesh > VFX > Audio (mixed) > Texture
    // Note: Blueprint and Text are now additive categories and handled separately
    let category = if has_audio
        && !has_skeletal_mesh
        && !has_static_mesh
        && !has_texture
        && !has_material
    {
        "Audio"
    } else if has_movies && !has_skeletal_mesh && !has_static_mesh && !has_texture && !has_material
    {
        "Movies"
    } else if has_ui && !has_skeletal_mesh && !has_static_mesh && !has_texture && !has_material {
        "UI"
    } else if has_skeletal_mesh {
        "Mesh"
    } else if has_static_mesh {
        "Static Mesh"
    } else if has_material {
        "VFX"
    } else if has_audio {
        "Audio"
    } else if has_texture {
        "Texture"
    } else if has_blueprint {
        // Blueprint-only mod (no other primary category detected)
        "Blueprint"
    } else if has_text {
        // Text-only mod (no other primary category detected)
        "Text"
    } else if let Some(c) = crate::xtra_classify::fallback_category(mod_contents) {
        c // repakxtra: Animation / Material / Audio / Data instead of Unknown
    } else {
        "Unknown"
    };

    // Determine character_name for display
    // Priority: multiple heroes > skin-specific name > single hero > empty
    let display_character_name = if heroes.len() > 1 {
        // Multiple heroes detected - leave empty so "Multiple Heroes" is shown
        String::new()
    } else if let Some(ref char_name) = character_name {
        // Single hero with skin-specific name
        char_name.clone()
    } else if let Some(name) = fallback {
        name // explicitly detected default skin, never inferred from a bare hero
    } else if heroes.len() == 1 {
        // Single hero without skin info
        heroes[0].clone()
    } else {
        String::new()
    };

    // Build additional categories list (Additive types)
    let mut additional_categories = Vec::new();
    if has_skeletal_mesh && category != "Mesh" {
        additional_categories.push("Mesh".to_string());
    }
    if has_static_mesh && category != "Static Mesh" {
        additional_categories.push("Static Mesh".to_string());
    }
    if has_texture && category != "Texture" {
        additional_categories.push("Texture".to_string());
    }
    if has_material && category != "VFX" {
        additional_categories.push("VFX".to_string());
    }
    if has_audio && category != "Audio" {
        additional_categories.push("Audio".to_string());
    }
    if has_ui && category != "UI" {
        additional_categories.push("UI".to_string());
    }
    if has_blueprint && category != "Blueprint" {
        additional_categories.push("Blueprint".to_string());
    }
    if has_text && category != "Text" {
        additional_categories.push("Text".to_string());
    }
    if crate::xtra_classify::is_galacta_compatible(mod_contents) {
        additional_categories.push("Project Galacta".to_string()); // repakxtra
    }

    // Build the combined mod_type string with " - " separator for easy splitting
    // Include additional categories in the display string
    let base_type = if !display_character_name.is_empty() {
        // Character detected - combine with " - " separator
        format!("{} - {}", display_character_name, category)
    } else if heroes.len() > 1 {
        // Multiple heroes
        format!("Multiple Heroes ({}) - {}", heroes.len(), category)
    } else {
        // No heroes detected - just category
        category.to_string()
    };

    // Append additional categories to the mod_type string
    let mod_type = if !additional_categories.is_empty() {
        format!("{} [{}]", base_type, additional_categories.join(", "))
    } else {
        base_type
    };

    // Determine final character_id: only set if exactly one hero detected
    let final_character_id = if heroes.len() == 1 {
        detected_char_id.unwrap_or_default()
    } else {
        String::new()
    };

    ModCharacteristics {
        mod_type,
        heroes,
        character_name: display_character_name,
        category: category.to_string(),
        additional_categories,
        character_id: final_character_id,
    }
}

/// Get mod characteristics as a display string (backward compatible)
/// Returns the mod_type string which uses " - " separator between character and category
/// Format: "Character - Category" or just "Category" if no character
pub fn get_current_pak_characteristics(mod_contents: Vec<String>) -> String {
    let chars = get_pak_characteristics_detailed(mod_contents);
    chars.mod_type
}

/// Finds every installed copy of the game's Paks folder, each with its launcher
/// ("steam" / "epic" / "loadingbay").
pub fn find_marvel_rivals() -> Vec<(PathBuf, &'static str)> {
    let mut found: Vec<(PathBuf, &'static str)> = Vec::new();
    #[cfg(debug_assertions)]
    if let Some(paks) = std::env::var_os("REPAKXTRA_SANDBOX_GAME") {
        // repakxtra: dev.ps1 -Sandbox, a fake game folder, and with -Installs fake Epic and Loading Bay ones beside it
        found.push((PathBuf::from(paks), "steam"));
        if let Some(root) = std::env::var_os("REPAKXTRA_SANDBOX_INSTALLS").map(PathBuf::from) {
            crate::xtra_installs::epic(&root.join("EpicManifests"), &mut found);
            crate::xtra_installs::loading_bay(std::iter::once(root), &mut found);
        }
        return found;
    }
    for lib in get_steam_library_paths() {
        crate::xtra_installs::add(&mut found, lib.join(r"steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks"), "steam");
    }
    #[cfg(target_os = "windows")]
    {
        crate::xtra_installs::epic(&crate::xtra_installs::epic_manifests(), &mut found);
        crate::xtra_installs::loading_bay(('C'..='Z').map(|d| PathBuf::from(format!(r"{d}:\"))), &mut found);
    }
    found
}

/// Reads `libraryfolders.vdf` to find additional Steam libraries.
/// Enhanced to check registry and multiple common locations.
pub(crate) fn get_steam_library_paths() -> Vec<PathBuf> { // repakxtra: pub(crate), xtra_kit.rs finds Steam's Blender
    let mut vdf_paths_to_check: Vec<PathBuf> = Vec::new();

    #[cfg(target_os = "windows")]
    {
        // Try to get Steam path from Windows registry first
        if let Some(steam_path) = get_steam_path_from_registry() {
            let vdf = steam_path.join("steamapps/libraryfolders.vdf");
            info!("Found Steam path from registry: {:?}", vdf);
            vdf_paths_to_check.push(vdf);
        }

        // Common Steam installation paths to check as fallbacks
        let common_paths = [
            "C:/Program Files (x86)/Steam",
            "C:/Program Files/Steam",
            "D:/Steam",
            "D:/Program Files (x86)/Steam",
            "D:/Program Files/Steam",
            "E:/Steam",
            "E:/SteamLibrary",
            "F:/Steam",
            "F:/SteamLibrary",
        ];

        for path in common_paths {
            let vdf = PathBuf::from(path).join("steamapps/libraryfolders.vdf");
            if !vdf_paths_to_check.contains(&vdf) {
                vdf_paths_to_check.push(vdf);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        // Expand home directory properly
        if let Some(home) = dirs::home_dir() {
            vdf_paths_to_check.push(home.join(".steam/steam/steamapps/libraryfolders.vdf"));
            vdf_paths_to_check.push(home.join(".local/share/Steam/steamapps/libraryfolders.vdf"));
        }
    }

    // Find first existing VDF file
    let vdf_path = vdf_paths_to_check.into_iter().find(|p| p.exists());

    let Some(vdf_path) = vdf_path else {
        info!("No Steam libraryfolders.vdf found");
        return vec![];
    };

    info!("Using Steam library config: {:?}", vdf_path);

    let content = fs::read_to_string(&vdf_path).ok().unwrap_or_default();
    let mut paths = Vec::new();

    for line in content.lines() {
        if line.trim().starts_with("\"path\"") {
            let path = line
                .split("\"")
                .nth(3)
                .map(|s| PathBuf::from(s.replace("\\\\", "\\")));
            info!("Found steam library path: {:?}", path);
            if let Some(p) = path {
                paths.push(p);
            }
        }
    }

    paths
}

/// Get Steam installation path from Windows registry
#[cfg(target_os = "windows")]
fn get_steam_path_from_registry() -> Option<PathBuf> {
    // repakxtra: read straight from the registry. Running reg.exe flashed a console window on every Steam lookup
    // (first-launch game detection, every preview kit check), which looked like malware to users.
    let path: String = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam").ok()?
        .get_value("SteamPath").ok()?;
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    info!("Found Steam path in registry: {}", path);
    Some(PathBuf::from(path))
}

#[cfg(not(target_os = "windows"))]
fn get_steam_path_from_registry() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod skin_identity_tests {
    use super::*;
    #[test]
    fn root_asset_folders_classify_the_same_under_each_mount() {
        crate::character_data::init_test_cache();
        for file in ["UI/Übung.uasset", "VFX/MI_Sparks.uasset", "Movies/Intro.bik", "StringTable/Hero.uasset", "WwiseAudio/Bank.bnk"] {
            let category = |prefix: &str| classify_files(&[format!("{prefix}{file}")]).category;
            assert_eq!(category("Marvel/Content/Marvel/"), category(""), "{file}");
            assert_eq!(category("/Game/Marvel/"), category(""), "{file}");
        }
    }

    #[test]
    fn real_asset_paths_preserve_default_skin_without_inventing_unknown_skins() {
        crate::character_data::init_test_cache();
        let classify = |path: &str| get_pak_characteristics_detailed(vec![path.to_string()]);
        let default = classify("Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset");
        let another = classify("/Game/Marvel/Characters/1026/1026001/Textures/T_1026_1026001.uasset");
        let claw = classify("Marvel/Content/Marvel/Characters/1026/1026300/Meshes/SK_1026_1026300.uasset");
        let unknown = classify("Marvel/Content/Marvel/Characters/1026/Shared/Textures/T_shared.uasset");
        assert_eq!(default.character_name, "Black Panther - Default");
        assert_eq!(default.character_name, another.character_name);
        assert_ne!(default.character_name, claw.character_name);
        assert_eq!(claw.character_name, "Black Panther - Galactic Claw");
        assert_eq!(unknown.character_name, "Black Panther");
    }
}
