//! What the tool does to a mod file somebody else is changing. The app runs the tool inside its own process, so a file the
//! tool keeps open is a file the app itself cannot rename, switch, or delete.
//! Needs a built UAssetTool.dll, as malformed_files.rs:
//!   cargo test -p uasset_app --test open_files
//! Not in CI or check.ps1: neither builds the .NET tool.
#![cfg(windows)]

use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const DELETE: u32 = 0x0001_0000;

fn copy(tmp: &Path, from: &str) -> PathBuf {
    let to = tmp.join(Path::new(from).file_name().unwrap());
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(from), &to).unwrap();
    to
}

#[test]
fn a_mod_file_can_be_renamed_while_and_after_the_tool_reads_it() {
    let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dll = std::env::var("UASSETTOOL_DLL").map(PathBuf::from).unwrap_or(workspace.join("target/uassettool/UAssetTool.dll"));
    std::fs::copy(&dll, exe_dir.join("UAssetTool.dll")).unwrap_or_else(|e| panic!("{}: {e}", dll.display()));
    let tmp = std::env::temp_dir().join(format!("repakxtra-open-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let pak = copy(&tmp, "malformed/00-control-pak.pak");
    let utoc = copy(&tmp, "package-names/fixture_9999999_P.utoc");
    let ucas = copy(&tmp, "package-names/fixture_9999999_P.ucas");
    let list = |f: &Path| uasset_toolkit::list_pak_files(&f.to_string_lossy(), None);
    let extract = || uasset_toolkit::extract_iostore(&utoc.to_string_lossy(), &tmp.join("out").to_string_lossy(), None);
    assert_eq!(list(&pak).unwrap().len(), 1);
    assert_eq!(extract().unwrap(), 1);

    // a rename holds a file with DELETE access, and only opens that share it can go on beside each other
    let renaming = |f: &Path| std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).open(f).unwrap();
    let held = [&pak, &utoc, &ucas].map(|f| renaming(f));
    assert_eq!(list(&pak).expect("a .pak being renamed is still read").len(), 1);
    assert_eq!(extract().expect("a container being renamed is still read"), 1);
    drop(held);

    // a pak the tool gives up on is closed at once, not when .NET next collects
    let bad = copy(&tmp, "malformed/01-pak-index-size-2gb.pak");
    list(&bad).unwrap_err();
    let exclusive = std::fs::OpenOptions::new().read(true).share_mode(0).open(&bad);
    assert!(exclusive.is_ok(), "the unreadable .pak is still open: {:?}", exclusive.err());
    drop(exclusive);
    let _ = std::fs::remove_dir_all(&tmp);
}
