//! repakxtra: by hand only (#[ignore]), the same file in the before and after builds.
//! details_lock_wait: how long a new IoStore mod's details (compute_mod_details, no cache) wait while a long Mod Updater
//! request (batch_to_json over a whole VFX mod) holds the native tool's one lock. One line per run.
//! dump_details: every mod's details JSON in a folder of copies, one line each, to diff the two builds.
//! Files are copies only, in DETAILS_BENCH_DIR: mods\long\PantherXElectricGreenVFX_9999999_P.utoc (a VFX mod),
//! mods\details\zzLionsGazeOverDefaultV4_9999999_P.pak (an IoStore mod with its .pak), usmap\Marvel.usmap, and gate\ (a
//! mods folder's copies). DETAILS_BENCH_RUNS (5), DETAILS_BENCH_DELAY_MS (300), DETAILS_BENCH_WARMUP (1),
//! DETAILS_BENCH_DUMP (dump_details' output file), DETAILS_BENCH_PAKS (the game's Paks folder).
//! Tests never touch the real data folder: xtra_parse_guard keeps its marker in the temp folder under test.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The folder of copies, None when DETAILS_BENCH_DIR is not set (the tests then do nothing).
fn dir() -> Option<PathBuf> {
    std::env::var("DETAILS_BENCH_DIR").ok().map(PathBuf::from)
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn ask(request: &serde_json::Value) -> serde_json::Value {
    let answer = uasset_toolkit::invoke_json(&request.to_string()).expect("tool call");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("tool answer");
    assert_eq!(answer["success"], true, "{}", answer["message"]);
    answer
}

fn uassets(dir: &Path) -> Vec<String> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "uasset"))
        .map(|e| e.path().to_string_lossy().replace('\\', "/"))
        .collect()
}

/// A mod's details as a new mod: an empty state, so never a cache hit.
fn details(pak: &Path) -> Result<crate::ModDetails, String> {
    crate::compute_mod_details(&pak.to_path_buf(), &Arc::new(Mutex::new(crate::AppState::default())))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[test]
#[ignore]
fn details_lock_wait() {
    let Some(root) = dir() else { return };
    let long_utoc = root.join(r"mods\long\PantherXElectricGreenVFX_9999999_P.utoc");
    let details_pak = root.join(r"mods\details\zzLionsGazeOverDefaultV4_9999999_P.pak");
    let usmap = root.join(r"usmap\Marvel.usmap");
    let paks = std::env::var("DETAILS_BENCH_PAKS").unwrap_or_else(|_| {
        r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks".to_string()
    });
    for p in [&long_utoc, &details_pak, &usmap] {
        assert!(p.is_file(), "missing {}", p.display());
    }
    uasset_toolkit::init_global_toolkit().expect("native tool");

    // Untimed, once: the long mod's assets, as the Mod Updater's first step extracts them
    let extracted = root.join("long_extract");
    if uassets(&extracted).is_empty() {
        let t = Instant::now();
        ask(&serde_json::json!({
            "action": "extract_iostore_legacy", "game_paks": paks, "mod_path": long_utoc,
            "output_path": extracted, "with_deps": false,
        }));
        println!("setup: extracted {} uassets in {:.0} ms", uassets(&extracted).len(), ms(t.elapsed()));
    }
    let files = uassets(&extracted);
    assert!(!files.is_empty());

    let runs = env_num("DETAILS_BENCH_RUNS", 5);
    let delay = Duration::from_millis(env_num("DETAILS_BENCH_DELAY_MS", 300));
    // DETAILS_BENCH_WARMUP=0: no warmup run in this process (a script starting one process per run does its own)
    let first = if env_num("DETAILS_BENCH_WARMUP", 1) == 0 { 1 } else { 0 };
    for run in first..=runs {
        let label = if run == 0 { "warmup".to_string() } else { format!("run={run}") };
        let out = root.join("long_json");
        let _ = std::fs::remove_dir_all(&out);
        let request = serde_json::json!({
            "action": "batch_to_json", "file_paths": files, "usmap_path": usmap,
            "output_path": out, "base_path": extracted.to_string_lossy().replace('\\', "/"),
        });
        // The long request, as convert_uassets_to_json sends it
        let long = std::thread::spawn(move || {
            let t = Instant::now();
            ask(&request);
            (t, Instant::now())
        });
        std::thread::sleep(delay);
        let start = Instant::now();
        let d = details(&details_pak).expect("details");
        let end = Instant::now();
        let (long_start, long_end) = long.join().unwrap();
        // Alone the details take a few ms, so the part before the long request ended is the wait for its lock
        let wait = if start < long_end { ms(end.min(long_end) - start) } else { 0.0 };
        let alone = Instant::now();
        let _ = details(&details_pak);
        let alone = alone.elapsed();
        println!(
            "{label} long_ms={:.0} details_wait_ms={wait:.0} details_total_ms={:.0} details_alone_ms={:.0} overlap={} files={} encrypted={} long_files={}",
            ms(long_end - long_start),
            ms(end - start),
            ms(alone),
            start < long_end,
            d.file_count,
            d.is_encrypted,
            files.len(),
        );
    }
}

#[test]
#[ignore]
fn dump_details() {
    let Some(root) = dir() else { return };
    let folder = root.join("gate");
    let out = std::env::var("DETAILS_BENCH_DUMP").expect("DETAILS_BENCH_DUMP: the file to write");
    let mut mods: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| ["pak", "bak_repak", "pak_disabled"].contains(&x)))
        .collect();
    mods.sort();
    let mut lines = String::new();
    for m in &mods {
        let name = m.file_name().unwrap().to_string_lossy();
        let line = match details(m) {
            Ok(d) => format!("{name}\tunlisted={}\t{}", d.unlisted, serde_json::to_string(&d).unwrap()),
            Err(e) => format!("{name}\terror\t{e}"),
        };
        lines.push_str(&line);
        lines.push('\n');
    }
    std::fs::write(&out, lines).unwrap();
    println!("dumped {} mods to {out}", mods.len());
}
