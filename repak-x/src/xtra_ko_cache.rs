//! repakxtra: keep decoded stock prompts beside the app's other caches, with the old temporary copies still readable.
use std::path::{Path, PathBuf};

pub(super) fn root() -> PathBuf {
    let dir = if cfg!(test) { std::env::temp_dir().join("repakxtra-test-ko") } else { crate::app_dir() };
    dir.join("ko")
}

fn roots(dir: &Path, keep: &Path) -> [PathBuf; 2] {
    let generation = dir.file_name().expect("a game and mappings key");
    [keep.join(generation).join("hero"), dir.join("hero")]
}

pub(super) fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    roots(dir, &root()).into_iter()
        .flat_map(|p| std::fs::read_dir(p).into_iter().flatten().flatten())
        .map(|e| e.path()).filter(|p| p.join(".done").is_file())
}

pub(super) fn saved(dir: &Path, stem: &str, widget: &str) -> Option<PathBuf> {
    find(&roots(dir, &root()), stem, widget)
}

fn find(dirs: &[PathBuf], stem: &str, widget: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(stem)).find(|p| p.join(".done").is_file() && p.join("json").join(format!("{widget}.json")).is_file())
}

fn sweep(keep: &Path, current: &Path) {
    for entry in std::fs::read_dir(keep).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let hex = |s: &str| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if name.to_string_lossy().split_once('-').is_some_and(|(game, map)| hex(game) && hex(map))
            && entry.path() != current && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The writer holds ONE. Keep just this game and mappings generation, like the temporary cache.
pub(super) fn destination(dir: &Path, stem: &str) -> PathBuf {
    let keep = root();
    let [current, old] = roots(dir, &keep);
    if let Err(e) = std::fs::create_dir_all(&current) {
        log::warn!("Could not keep decoded KO prompts, using temporary storage: {e}");
        return old.join(stem);
    }
    sweep(&keep, current.parent().unwrap());
    current.join(stem)
}

/// Stock files in the same generation have the same mappings and game inputs. Never share a mod's output.
fn reuse(previous: &[PathBuf], base: &Path, rel: &Path, kind: &str) -> bool {
    let decoded = Path::new(kind).join(rel).with_extension(kind);
    previous.iter().any(|other| {
        let src = other.join(&decoded);
        if !src.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) { return false; }
        let input = Path::new("extract").join(rel);
        for ext in ["uasset", "uexp", "ubulk"] {
            let file = input.with_extension(ext);
            match (std::fs::read(base.join(&file)), std::fs::read(other.join(&file))) {
                (Ok(a), Ok(b)) if a == b => (),
                (Err(a), Err(b)) if ext != "uasset" && a.kind() == std::io::ErrorKind::NotFound && b.kind() == a.kind() => (),
                _ => return false,
            }
        }
        super::link_or_copy(&src, &base.join(&decoded)).is_some()
    })
}

pub(super) fn conversions(base: &Path, widget: &str, previous: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let ex = base.join("extract");
    let mut files = Vec::new();
    super::uassets(&ex, &mut files);
    let (mut json, mut png) = (Vec::new(), Vec::new());
    for f in files {
        let r = super::rel(&ex, &f);
        let kind = if r.eq_ignore_ascii_case(widget) {
            json.push(f.to_string_lossy().into_owned());
            continue;
        } else if r.starts_with("Marvel/Content/Marvel/UI/Materials/") && f.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("mi_")) {
            "json"
        } else if r.starts_with("Marvel/Content/Marvel/UI/Textures/") {
            "png"
        } else {
            continue;
        };
        if !reuse(previous, base, f.strip_prefix(&ex).unwrap(), kind) {
            let jobs = if kind == "json" { &mut json } else { &mut png };
            jobs.push(f.to_string_lossy().into_owned());
        }
    }
    (json, png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_stock_files_skip_conversion() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old");
        let new = d.path().join("new");
        let r = Path::new("Marvel/Content/Marvel/UI/Textures/X.uasset");
        for base in [&old, &new] {
            let asset = base.join("extract").join(r);
            std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
            std::fs::write(asset, "texture").unwrap();
        }
        let png = old.join("png").join(r.with_extension("png"));
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        std::fs::write(png, "image").unwrap();
        let previous = [old];
        assert_eq!(conversions(&new, "W", &[]).1.len(), 1);
        let bulk = new.join("extract").join(r.with_extension("ubulk"));
        std::fs::write(&bulk, "changed").unwrap();
        assert_eq!(conversions(&new, "W", &previous).1.len(), 1);
        std::fs::remove_file(bulk).unwrap();
        assert!(conversions(&new, "W", &previous).1.is_empty());
        assert_eq!(std::fs::read(new.join("png").join(r.with_extension("png"))).unwrap(), b"image");
    }

    #[test]
    fn a_kept_prompt_survives_temp_cleanup_and_only_complete_prompts_win() {
        let d = tempfile::tempdir().unwrap();
        let keep = d.path().join("data/ko");
        let temp = d.path().join("temp/0000000000000001-0000000000000002");
        let paths = roots(&temp, &keep);
        let [new, old] = paths.clone().map(|p| p.join("W"));
        let cached = || find(&paths, "W", "W");
        assert_eq!(cached(), None);
        for dir in [&old, &new] {
            std::fs::create_dir_all(dir.join("json")).unwrap();
            std::fs::write(dir.join(".done"), "").unwrap();
        }
        std::fs::write(old.join("json/W.json"), "{}").unwrap();
        assert_eq!(cached(), Some(old));
        std::fs::write(new.join("json/W.json"), "{}").unwrap();
        assert_eq!(cached(), Some(new.clone()));
        std::fs::remove_dir_all(temp).unwrap();
        assert_eq!(cached(), Some(new));
        let other = keep.join("unrelated");
        std::fs::create_dir_all(&other).unwrap();
        sweep(&keep, paths[0].parent().unwrap());
        assert!(cached().is_some());
        sweep(&keep, &keep.join("0000000000000002-0000000000000002"));
        assert_eq!(cached(), None);
        assert!(other.exists());
    }
}
