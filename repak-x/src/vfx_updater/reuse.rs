//! Short-lived copies of complete tool outputs for a repeat update or a retry under another policy.
//! Decisions, layout comparisons, verification and writes still run against a fresh working directory.

use super::{models::VfxPipelineProgress, progress::VfxProgressSink};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::future::Future;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_INPUT: u64 = 64 << 20;
const MAX_KEPT: usize = 32 << 20;
type Key = [u8; 32];

#[derive(Clone)]
pub(super) enum Input {
    Mod(String, String),
    Assets(String, String),
}

struct Batch {
    key: Key,
    files: Vec<(PathBuf, u64)>,
    data: Box<[u8]>,
    result: Vec<PathBuf>,
}

static RECENT: Mutex<(PathBuf, VecDeque<Arc<Batch>>)> = Mutex::new((PathBuf::new(), VecDeque::new()));

pub(crate) fn clear() {
    RECENT.lock().unwrap().1.clear();
}

pub(crate) fn start(build: &Path) {
    let mut recent = RECENT.lock().unwrap();
    if recent.0 != build {
        *recent = (build.to_owned(), VecDeque::new());
    }
}

fn keep(batch: Batch) {
    let mut recent = RECENT.lock().unwrap();
    let entries = &mut recent.1;
    let batch = Arc::new(batch);
    let weak = Arc::downgrade(&batch);
    entries.push_back(batch);
    while entries.len() > 12 || entries.iter().map(|b| b.data.len()).sum::<usize>() > MAX_KEPT {
        entries.pop_front();
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(180)).await;
        if let Some(b) = weak.upgrade() {
            RECENT.lock().unwrap().1.retain(|v| !Arc::ptr_eq(v, &b));
        }
    });
}

fn tree(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let e = entry.ok()?;
        if e.file_type().is_dir() { continue; }
        if !e.file_type().is_file() || paths.len() >= 4096 { return None; }
        paths.push(e.into_path());
    }
    Some(paths)
}

fn add(h: &mut Sha256, s: &str) {
    h.update(s.len().to_le_bytes());
    h.update(s.as_bytes());
}

fn key(input: &Input) -> Option<Key> {
    let mut h = Sha256::new();
    h.update([u8::from(matches!(input, Input::Mod(..)))]);
    let mut left = MAX_INPUT;
    let mut file = |name: &str, path: &Path| {
        let mut f = File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        left = left.checked_sub(len)?;
        add(&mut h, name);
        h.update(len.to_le_bytes());
        (io::copy(&mut f, &mut h).ok()? == len).then_some(())
    };
    match input {
        Input::Mod(game, path) => {
            let toc = Path::new(path);
            let files = crate::xtra_vfx_names::checked_files(toc).ok()?;
            for (p, _, _) in &files { file(p.to_str()?, p)?; }
            add(&mut h, &crate::xtra_vfx_names::snapshot(&files));
            add(&mut h, game);
            add(&mut h, &crate::xtra_vfx::build_hash(Path::new(game))?);
        }
        Input::Assets(usmap, dir) => {
            file(usmap, Path::new(usmap))?;
            // The tool also consults unlisted packages for schemas. Include every sidecar and the ordered list.
            let root = Path::new(dir);
            for p in tree(root)? { file(p.strip_prefix(root).ok()?.to_str()?, &p)?; }
        }
    }
    Some(h.finalize().into())
}

impl Batch {
    fn save(key: Key, dir: &Path, paths: &[String]) -> Option<Self> {
        let result = paths.iter().map(|p| Path::new(p).strip_prefix(dir).ok().map(Path::to_owned)).collect::<Option<Vec<_>>>()?;
        let mut files = Vec::new();
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).ok()?;
        for p in tree(dir)? {
            if fs::metadata(&p).ok()?.len() > MAX_INPUT { return None; }
            let n = io::copy(&mut File::open(&p).ok()?, &mut encoder).ok()?;
            if encoder.get_ref().len() > MAX_KEPT { return None; }
            files.push((p.strip_prefix(dir).ok()?.to_owned(), n));
        }
        let data = encoder.finish().ok()?.into_boxed_slice();
        (data.len() <= MAX_KEPT).then_some(Self { key, files, data, result })
    }

    fn restore(&self, dir: &Path) -> io::Result<Vec<String>> {
        let mut decoder = zstd::stream::Decoder::new(self.data.as_ref())?;
        for (rel, len) in &self.files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap())?;
            if io::copy(&mut decoder.by_ref().take(*len), &mut File::create_new(p)?)? != *len {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(self.result.iter().map(|p| dir.join(p).to_string_lossy().replace('\\', "/")).collect())
    }
}

fn eligible(input: &Input, dir: &Path) -> bool {
    let base = crate::xtra_vfx::base_dir();
    let Ok(path) = dir.strip_prefix(base) else { return false };
    let mut parts = path.components();
    if !parts.next().is_some_and(|p| p.as_os_str().to_string_lossy().starts_with("run-")) { return false; }
    let rel = parts.as_path();
    match input {
        Input::Mod(_, path) => rel == Path::new("mod_extract") && Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("utoc")),
        Input::Assets(_, root) => {
            let Some(parent) = dir.parent() else { return false };
            let stage = match rel.to_str().unwrap_or("").replace('\\', "/").as_str() {
                "stage/niagara/mod_json" => "mod",
                "stage/relayout/now_json" => "now",
                "stage/relayout/old_json" => "old",
                "mod_json" => "mod_extract",
                _ => return false,
            };
            Path::new(root) == parent.join(stage)
        }
    }
}

pub(super) async fn run(input: Input, output: &str, progress: &dyn VfxProgressSink, work: impl Future<Output = Result<Vec<String>, String>>) -> Result<Vec<String>, String> {
    let dir = Path::new(output);
    if !eligible(&input, dir) || crate::xtra_vfx::game_running() || dir.exists() && !dir.read_dir().is_ok_and(|mut d| d.next().is_none()) {
        return work.await;
    }
    let first = input.clone();
    let Some(id) = crate::blocking(move || Ok(key(&first))).await? else { return work.await };
    let hit = RECENT.lock().unwrap().1.iter().find(|b| b.key == id).cloned();
    let dest = dir.to_owned();
    if let Some(batch) = hit {
        if std::env::var_os("REPAKXTRA_TIMING").is_some() { eprintln!("[decode timing] hit {} files, {} bytes", batch.files.len(), batch.data.len()); }
        let result = crate::blocking(move || batch.restore(&dest).map_err(|e| e.to_string())).await?;
        let (step, stage, message) = match input {
            Input::Mod(..) => (1, "Extract Mod Assets", format!("Extracted {} assets", result.len())),
            Input::Assets(..) => (2, "Converting UAssets to JSON", "Converting assets...".into()),
        };
        progress.emit(VfxPipelineProgress { stage: stage.into(), step, current: 1, total: 1, message });
        return Ok(result);
    }
    let paths = work.await?;
    let result = paths.clone();
    let saved = crate::blocking(move || {
        let complete = match &input {
            Input::Mod(_, path) => crate::xtra_vfx_inventory::complete_extract(Path::new(path), &dest, &result) == Some(true),
            Input::Assets(_, root) => fs::read_to_string(Path::new(root).join("uasset_list.txt")).is_ok_and(|s| s.lines().count() == result.len()),
        };
        if !complete || result.is_empty() || key(&input) != Some(id) { return Ok(None); }
        Ok(Batch::save(id, &dest, &result))
    }).await?;
    if let Some(batch) = saved {
        if std::env::var_os("REPAKXTRA_TIMING").is_some() { eprintln!("[decode timing] miss {} files, {} bytes", batch.files.len(), batch.data.len()); }
        if !crate::xtra_vfx::game_running() { keep(batch); }
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_including_the_mapping_and_unlisted_schemas_counts() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("input");
        fs::create_dir(&dir).unwrap();
        let usmap = temp.path().join("mapping");
        let assets = Input::Assets(usmap.display().to_string(), dir.display().to_string());
        let files = [usmap.clone(), dir.join("uasset_list.txt"), dir.join("a.uasset"), dir.join("a.uexp"), dir.join("b.uasset")];
        for f in &files { fs::write(f, b"aa").unwrap(); }
        let before = key(&assets).unwrap();
        for f in &files {
            fs::write(f, b"ab").unwrap();
            assert_ne!(key(&assets), Some(before));
            fs::write(f, b"aa").unwrap();
        }
        assert_eq!(key(&assets), Some(before));
        fs::write(dir.join("a.ubulk"), []).unwrap();
        assert_ne!(key(&assets), Some(before));
    }

    #[test]
    fn retry_files_are_independent_and_never_overwrite_a_destination() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("source");
        fs::create_dir_all(dir.join("folder")).unwrap();
        let a = dir.join("folder/a.json");
        fs::write(&a, b"first").unwrap();
        fs::write(dir.join("b.json"), b"second").unwrap();
        let kept = Batch::save([0; 32], &dir, &[a.to_string_lossy().into_owned()]).unwrap();
        fs::write(a, b"changed").unwrap();
        let out = temp.path().join("next");
        let files = kept.restore(&out).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(fs::read(&files[0]).unwrap(), b"first");
        assert_eq!(fs::read(out.join("b.json")).unwrap(), b"second");
        assert_eq!(kept.restore(&out).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn only_the_updaters_input_decodes_can_be_reused() {
        let root = crate::xtra_vfx::base_dir();
        let stage = root.join("run-1/stage");
        let input = Input::Assets("map".into(), stage.join("niagara/mod").display().to_string());
        assert!(eligible(&input, &stage.join("niagara/mod_json")));
        assert!(!eligible(&input, &stage.join("relayout/check_json")));
        assert!(!eligible(&input, &root.join("scan/niagara/mod_json")));
        assert!(!eligible(&input, &stage.join("../mod_json")));
    }
}
