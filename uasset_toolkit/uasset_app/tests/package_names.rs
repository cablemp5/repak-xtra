//! The Mod Updater's package name repair (repair_package_names) on synthetic containers (tests/fixtures/package-names):
//! the game spells a package's name as a base plus a number ("/Game/Fixture/T_Icon" number 2) and the mod as one name
//! ("/Game/Fixture/T_Icon_1"), and the mod's name map has no "/Game/Fixture/T_Icon" entry. The game's container has its
//! signed flag set, with empty signatures. Needs a built UAssetTool.dll, as malformed_files.rs:
//!   cargo test -p uasset_app --test package_names
//! Not in CI or check.ps1: neither builds the .NET tool.
#![cfg(windows)]

use std::path::{Path, PathBuf};

fn repair(input: &Path, output: &Path, game: &Path) -> serde_json::Value {
    let request = serde_json::json!({"action": "repair_package_names", "file_path": input, "output_path": output, "game_paks": game});
    serde_json::from_str(&uasset_toolkit::invoke_json(&request.to_string()).unwrap()).unwrap()
}

#[test]
fn a_missing_base_name_is_added_and_reads_back() {
    let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dll = std::env::var("UASSETTOOL_DLL").map(PathBuf::from).unwrap_or(workspace.join("target/uassettool/UAssetTool.dll"));
    std::fs::copy(&dll, exe_dir.join("UAssetTool.dll")).unwrap_or_else(|e| panic!("{}: {e}", dll.display()));

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/package-names");
    let tmp = std::env::temp_dir().join(format!("repakxtra-package-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let input = tmp.join("fixture_9999999_P.utoc");
    for ext in ["utoc", "ucas"] {
        std::fs::copy(fixtures.join("fixture_9999999_P").with_extension(ext), input.with_extension(ext)).unwrap();
    }
    let game = fixtures.join("Paks");

    let out = tmp.join("repaired_9999999_P.utoc");
    let first = repair(&input, &out, &game);
    assert_eq!(first["success"], true, "{first}");
    assert!(first["message"].as_str().unwrap().starts_with("Repaired 1 package names"), "{first}");

    // the repaired copy reads back through the same header checks and now matches the game's name
    let again = repair(&out, &tmp.join("again_9999999_P.utoc"), &game);
    assert_eq!(again["success"], true, "{again}");
    assert!(again["message"].as_str().unwrap().starts_with("Repaired 0 package names"), "{again}");
    let files = uasset_toolkit::list_iostore_files(&out.to_string_lossy(), None).unwrap().files;
    assert!(files.iter().any(|f| f.ends_with("Fixture/T_Icon_1.uasset")), "{files:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}
