//! By hand: every command a Library scan runs, in the order of brokenMods.ts, timed one by one on a copied library.
use crate::AppState;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Manager};

fn var(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set")))
}

fn norm(p: &str) -> String {
    let p = p.replace('/', "\\").to_lowercase();
    [".pak.bak_repak", ".bak_repak", ".pak"].iter().find_map(|e| p.strip_suffix(e)).unwrap_or(&p).to_string()
}

/// The update beside a renamed original (brokenMods.ts updateBeside).
fn beside(p: &str) -> String {
    let stem = p.strip_suffix("_p").unwrap_or(p);
    let (name, order) = stem.rsplit_once('_').filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map_or((stem, String::new()), |(n, o)| (n, format!("_{o}")));
    let name = name.strip_suffix("_broken").map(str::to_string).or_else(|| Some(format!("{}_partial", name.strip_suffix("_original")?))).unwrap_or_else(|| name.into());
    format!("{name}{order}{}", if p.ends_with("_p") { "_p" } else { "" })
}

/// Those a check that an update settles is still asked about.
fn unsettled(paths: &[String], made: &HashMap<String, bool>) -> Vec<String> {
    let now = |p: &str| made.get(p).copied().unwrap_or(false);
    paths.iter().filter(|p| !now(&norm(p)) && !now(&beside(&norm(p)))).cloned().collect()
}

struct Steps {
    began: Instant,
    rows: Vec<(String, f32, f32, String)>,
}

impl Steps {
    async fn time<T>(&mut self, name: &str, said: impl Fn(&T) -> String, run: impl std::future::Future<Output = T>) -> T {
        let at = self.began.elapsed().as_secs_f32();
        let t = run.await;
        let (took, said) = (self.began.elapsed().as_secs_f32() - at, said(&t));
        eprintln!("STEP {at:.3} {took:.3} {name}: {said}");
        self.rows.push((name.into(), at, took, said));
        t
    }
}

async fn check(s: &mut Steps, app: &AppHandle, paths: &[String]) -> (serde_json::Value, HashMap<String, bool>) {
    let state = || app.state::<Arc<Mutex<AppState>>>();
    let judged = s.time("badges", |v: &serde_json::Value| format!("{} verdicts", v["verdicts"].as_array().unwrap().len()), async {
        serde_json::to_value(crate::xtra_broken::xtra_broken_mods(None, Some(true), app.clone(), paths.to_vec(), state()).await.unwrap()).unwrap()
    }).await;
    let made = s.time("made here", |m: &HashMap<String, bool>| m.len().to_string(), async {
        let m = serde_json::to_value(crate::xtra_stamp::xtra_made_mods(paths.to_vec(), state())).unwrap();
        m.as_array().unwrap().iter().map(|m| (norm(m["path"].as_str().unwrap()), m["current"] == true)).collect()
    }).await;
    (judged, made)
}

async fn whole_scan(app: &AppHandle, paths: &[String]) -> (Steps, serde_json::Value) {
    let state = || app.state::<Arc<Mutex<AppState>>>();
    let mut s = Steps { began: Instant::now(), rows: Vec::new() };
    let count = |r: &Result<usize, String>| format!("{r:?}");
    let on = |p: &String| !p.to_lowercase().ends_with(".bak_repak");
    assert!(!crate::xtra_vfx::xtra_scan_stopped(Some(true)));
    if crate::xtra_scan_native::enabled() {
        let made = crate::xtra_stamp::xtra_made_mods(paths.to_vec(), state());
        let made = serde_json::to_value(made).unwrap();
        let made = made.as_array().unwrap().iter().map(|m| (norm(m["path"].as_str().unwrap()), m["current"] == true)).collect();
        let asked = unsettled(paths, &made);
        s.time("one read", count, crate::xtra_scan_native::xtra_scan_native(app.clone(), paths.to_vec(), asked, None, state())).await.unwrap();
    }
    // no records are dropped and no mappings come in here, so the one read is not asked a second time
    let (mut judged, made) = check(&mut s, app, paths).await;
    let regular = unsettled(paths, &made);
    for enabled in [true, false] {
        let of = |l: &[String]| l.iter().filter(|p| on(p) == enabled).cloned().collect::<Vec<_>>();
        let (vfx, all) = (of(&regular), of(paths));
        if all.is_empty() {
            continue;
        }
        let pass = if enabled { "on" } else { "off" };
        for step in ["effects", "materials", "layout", "meshes", "materials, older copies"] {
            let run = async {
                match step {
                    "effects" => crate::xtra_niagara::xtra_vfx_layout_scan(app.clone(), vfx.clone(), state()).await,
                    "materials" => crate::xtra_vfx_check::xtra_vfx_check_scan(app.clone(), vfx.clone(), Some(true), state()).await,
                    "layout" => crate::xtra_layout::xtra_layout_scan(app.clone(), all.clone(), state()).await,
                    "meshes" => crate::xtra_mesh::xtra_mesh_scan(app.clone(), all.clone(), state()).await,
                    _ => crate::xtra_vfx_check::xtra_vfx_check_scan(app.clone(), vfx.clone(), Some(false), state()).await,
                }
            };
            if s.time(&format!("{step} ({pass})"), count, run).await.unwrap() > 0 {
                judged = check(&mut s, app, paths).await.0;
            }
        }
    }
    let kit = crate::xtra_previews::previews_available();
    if kit {
        let mut found = 0;
        for some in paths.chunks(40) {
            found += s.time("textures", count, crate::xtra_viewer::run_texcheck(app.clone(), some.to_vec(), state())).await.unwrap();
        }
        if found > 0 {
            judged = check(&mut s, app, paths).await.0;
        }
    }
    s.time("end", |stopped: &bool| format!("stopped early: {stopped}, textures checked by the kit: {kit}"), async {
        let stopped = crate::xtra_vfx::xtra_scan_stopped(None);
        crate::xtra_vfx::xtra_scan_release();
        stopped
    }).await;
    (s, judged)
}

#[test]
fn the_update_beside_a_renamed_original_is_found() {
    for (a, b) in [("a_broken_9999999_p", "a_9999999_p"), ("a_original_9999999_p", "a_partial_9999999_p"), ("broken_glass_9999999_p", "broken_glass_9999999_p"), ("a_broken_p", "a_p")] {
        assert_eq!(beside(a), b);
    }
}

/// SCAN_TRUTH: a finished scan's verdicts, for its list of mods. The app folder is inside SCAN_BOX. SCAN_RUNS: how many scans, one after the other. SCAN_EVERY: every so many mods only. SCAN_LOG: a file for the app's log.
#[test]
#[ignore = "needs a mod library, and times it"]
fn a_whole_library_scan() {
    assert!(crate::app_dir().starts_with(var("SCAN_BOX")));
    if let Some(log) = std::env::var_os("SCAN_LOG") {
        simplelog::WriteLogger::init(log::LevelFilter::Info, simplelog::Config::default(), std::fs::File::create(log).unwrap()).unwrap();
    }
    let shown: serde_json::Value = serde_json::from_slice(&std::fs::read(var("SCAN_TRUTH").join("verdicts.json")).unwrap()).unwrap();
    let all: Vec<String> = serde_json::from_value(shown["mods"].clone()).unwrap();
    let every = std::env::var("SCAN_EVERY").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let mods: Vec<String> = all.into_iter().filter(|m| !crate::xtra_setup::is_managed_loader(Path::new(m))).step_by(every).collect();
    let state = Arc::new(Mutex::new(AppState { game_path: Path::new(&mods[0]).parent().unwrap().to_path_buf(), ..Default::default() }));
    let mut context = tauri::generate_context!("tauri.conf.json", test = true);
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default().any_thread().manage(state).build(context).unwrap();
    // the library's own read of its mods, which a scan starts after
    let read = Instant::now();
    let st = app.state::<Arc<Mutex<AppState>>>().inner().clone();
    let stamp = std::env::var_os("SCAN_STAMP_BLUEPRINTS").is_some().then(|| {
        let dir = st.lock().unwrap().game_path.clone();
        let paks = crate::xtra_broken::paks_dir(&dir).unwrap();
        let generation = crate::xtra_vfx::build_hash(&paks).unwrap();
        (paks, generation, crate::xtra_broken::game_updated(&dir))
    });
    let mut protected = std::collections::HashSet::new();
    for m in &mods {
        let p = Path::new(m);
        if let Ok(utoc) = crate::xtra_vfx_check::selected_toc(p) {
            let Ok(d) = crate::compute_mod_details_for(&p.to_path_buf(), utoc, &st) else { continue };
            if crate::xtra_never_touch::never_touch(&d.files) {
                protected.insert(m.as_str());
                if let Some((paks, generation, updated)) = &stamp {
                    let snapshot = crate::xtra_vfx_names::snapshot_at(p).unwrap();
                    crate::xtra_stamp::xtra_vfx_stamp(m.clone(), snapshot, paks.display().to_string(), String::new(), Some(*updated), generation.clone(), None).unwrap();
                }
            }
        }
    }
    eprintln!("the mods' details, before the scan: {:.1}s", read.elapsed().as_secs_f32());
    let runs = std::env::var("SCAN_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(2);
    for run in 1..=runs {
        eprintln!("SCAN {run} of {} mods starts", mods.len());
        let (s, judged) = tauri::async_runtime::block_on(whole_scan(app.handle(), &mods));
        let all = s.began.elapsed().as_secs_f32();
        let mut by: BTreeMap<&str, (f32, usize)> = BTreeMap::new();
        for (name, _, took, _) in &s.rows {
            let e = by.entry(name).or_default();
            *e = (e.0 + took, e.1 + 1);
        }
        let mut by: Vec<_> = by.into_iter().collect();
        by.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        eprintln!("SCAN {run} took {all:.1}s");
        let badges: Vec<_> = judged["verdicts"].as_array().unwrap().iter()
            .filter(|v| v["path"].as_str().is_some_and(|p| protected.contains(p))).collect();
        eprintln!("Blueprints {} badges {} stamped {}", protected.len(), badges.len(), stamp.is_some());
        assert!(badges.iter().all(|v| v["kind"] == "risky" || v["kind"] == "broken"));
        by.iter().for_each(|(name, (took, n))| eprintln!("  {took:8.2}s  {n}x {name}"));
        std::fs::write(var("SCAN_BOX").join(format!("whole-{run}.json")), serde_json::to_vec(&judged).unwrap()).unwrap();
    }
}
