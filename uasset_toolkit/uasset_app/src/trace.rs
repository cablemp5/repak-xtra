//! Carry the scan miss to the thread that actually starts the tool.
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

static TIMING: LazyLock<bool> = LazyLock::new(|| {
    if std::env::var_os("REPAKXTRA_TIMING").is_none() {
        return false;
    }
    clear_logs(&std::env::temp_dir());
    true
});

pub fn enabled() -> bool {
    *TIMING
}

fn clear_logs(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name.to_str().and_then(|s| s.strip_prefix("repakxtra-uat-")?.strip_suffix(".log")?.parse::<u32>().ok()).is_some() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

struct Miss {
    name: String,
    reason: &'static str,
}

tokio::task_local! {
    static MISS: Arc<Miss>;
}

/// the mod the updater is on, for the calls it makes from the window, which carry no mod
static WORKING_ON: Mutex<String> = Mutex::new(String::new());

pub fn working_on(path: &Path) {
    if *TIMING {
        *WORKING_ON.lock().unwrap_or_else(|e| e.into_inner()) = name(path);
    }
}

fn unnamed() -> String {
    let on = WORKING_ON.lock().unwrap_or_else(|e| e.into_inner());
    if on.is_empty() { "-".into() } else { on.clone() }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub async fn scan<F: Future>(path: &Path, reason: &'static str, work: F) -> F::Output {
    if !*TIMING {
        return work.await;
    }
    MISS.scope(Arc::new(Miss { name: name(path), reason }), work).await
}

pub fn blocking<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    carry(*TIMING, work)
}

fn carry<T>(enabled: bool, work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let miss = if enabled { MISS.try_with(Arc::clone).ok() } else { None };
    move || match miss {
        Some(m) => MISS.sync_scope(m, work),
        None => work(),
    }
}

fn line(mode: &str, action: &str, miss: &Miss) -> String {
    format!("[uat start] {mode} action={action:?} mod={:?} miss={}", miss.name, miss.reason)
}

pub fn listing<T>(path: &Path, reason: &'static str, work: impl FnOnce() -> T) -> T {
    if !*TIMING {
        return work();
    }
    MISS.sync_scope(Arc::new(Miss { name: name(path), reason }), work)
}

pub fn cli(action: &str, pid: u32) {
    if *TIMING {
        let miss = MISS.try_with(Arc::clone).unwrap_or_else(|_| Arc::new(Miss { name: unnamed(), reason: "uncached-request" }));
        eprintln!("{} pid={pid}", line("cli", action, &miss));
    }
}

fn dll_line(json: &str) -> String {
    // Read only the action and file name. Requests can include keys and thousands of paths.
    #[derive(serde::Deserialize, Default)]
    struct Request {
        action: String,
        file_path: Option<String>,
        mod_path: Option<String>,
    }
    let r: Request = serde_json::from_str(json).unwrap_or_default();
    let miss = MISS.try_with(Arc::clone).unwrap_or_else(|_| {
        let reason = match r.action.as_str() {
            "list_iostore_files" | "list_pak" => "container-list-required",
            "idle" | "collect" => "maintenance",
            _ => "uncached-request",
        };
        Arc::new(Miss { name: r.mod_path.as_deref().or(r.file_path.as_deref()).map_or_else(unnamed, |p| name(Path::new(p))), reason })
    });
    line("dll", &r.action, &miss)
}

pub(super) fn dll(json: &str) -> Option<String> {
    enabled().then(|| dll_line(json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_only_worker_logs() {
        let dir = std::env::temp_dir().join(format!("uat-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("repakxtra-uat-123.log");
        let keep = dir.join("repakxtra-uat-other.log");
        std::fs::write(&log, "").unwrap();
        std::fs::write(&keep, "").unwrap();
        clear_logs(&dir);
        assert!(!log.exists() && keep.exists());
        std::fs::remove_file(keep).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn only_the_requested_action_and_mod_cross_the_thread_boundary() {
        let json = r#"{"action":"list_pak","file_path":"private/a.pak","aes_key":"secret"}"#;
        let miss = Arc::new(Miss { name: "b\n.pak".into(), reason: "mesh-missing" });
        let traced = MISS.scope(miss, async {
            let off = tokio::task::spawn_blocking(carry(false, move || dll_line(json))).await.unwrap();
            assert_eq!(off, r#"[uat start] dll action="list_pak" mod="a.pak" miss=container-list-required"#);
            tokio::task::spawn_blocking(carry(true, move || dll_line(json))).await.unwrap()
        }).await;
        assert_eq!(traced, r#"[uat start] dll action="list_pak" mod="b\n.pak" miss=mesh-missing"#);
        assert_eq!(dll_line(json), r#"[uat start] dll action="list_pak" mod="a.pak" miss=container-list-required"#);
    }
}
