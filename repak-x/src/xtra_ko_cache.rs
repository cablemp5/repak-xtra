//! repakxtra: reuse decoded stock prompts within the current temporary generation.
use std::path::{Path, PathBuf};

pub(super) fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir.join("hero")).into_iter().flatten().flatten()
        .map(|e| e.path()).filter(|p| p.join(".done").is_file())
}

/// A finished prompt. `whole`: only one UAssetTool made, whose JSON a widget can be built from. It keeps the widget it was read from, and our own reader's short JSON has none beside it.
pub(super) fn saved(dir: &Path, stem: &str, widget: &str, whole: bool) -> Option<PathBuf> {
    let base = dir.join("hero").join(stem);
    let has = |kind: &str, ext: &str| base.join(kind).join(format!("{widget}.{ext}")).is_file();
    (base.join(".done").is_file() && has("json", "json") && (!whole || has("extract", "uasset"))).then_some(base)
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
    fn only_complete_prompts_in_the_same_generation_are_reused() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().join("hero/W");
        std::fs::create_dir_all(base.join("json")).unwrap();
        let cached = || saved(d.path(), "W", "W", false);
        std::fs::write(base.join(".done"), "").unwrap();
        assert_eq!(cached(), None);
        std::fs::write(base.join("json/W.json"), "{}").unwrap();
        assert_eq!(cached(), Some(base.clone()));
        assert_eq!(saved(&d.path().join("next"), "W", "W", false), None);
        std::fs::remove_file(base.join(".done")).unwrap();
        assert_eq!(cached(), None);
        assert_eq!(entries(d.path()).count(), 0);
    }

    #[test]
    fn a_short_prompt_is_never_what_a_widget_is_built_from() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().join("hero/W");
        for kind in ["json", "extract"] { std::fs::create_dir_all(base.join(kind)).unwrap(); }
        std::fs::write(base.join(".done"), "").unwrap();
        std::fs::write(base.join("json/W.json"), "{}").unwrap();
        assert_eq!((saved(d.path(), "W", "W", false), saved(d.path(), "W", "W", true)), (Some(base.clone()), None), "our own reader's");
        std::fs::write(base.join("extract/W.uasset"), "widget").unwrap();
        assert_eq!(saved(d.path(), "W", "W", true), Some(base), "UAssetTool's");
    }
}
