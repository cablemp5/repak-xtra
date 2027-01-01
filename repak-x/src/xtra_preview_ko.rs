//! Reads a KO prompt mod for its preview with the app's own readers (REPAKXTRA_NATIVE_PREVIEWS): its widget, and the materials and textures that draws with.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use serde_json::json;
use tauri::State;

use crate::xtra_preview_json::{mod_files, no, Assets, Res};
use crate::AppState;

/// Classes a preview draws nothing of.
const UNSEEN: [&str; 4] = ["MovieSceneCompiledData", "MovieSceneBuiltInEasingFunction", "WidgetBlueprintGeneratedClass", "Function"];

fn material(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("/ui/materials/") && p.rsplit('/').next().is_some_and(|n| n.starts_with("mi_"))
}

fn texture(path: &str) -> bool {
    path.to_ascii_lowercase().contains("/ui/textures/")
}

/// The length of its JSON as four bytes, that JSON, then the textures as PNGs one after another.
fn read(all: &Assets, widget: &str) -> Res<Vec<u8>> {
    if all.files.game.place(widget).is_none() {
        return no("a widget the game does not have");
    }
    let named = |path: &str| all.files.head(path).map(|h| h.name.clone()).ok_or_else(|| format!("{path} does not read"));
    let widget = &*named(widget)?;
    let imported = |path: &str| all.files.head(path).map(|h| h.imported.clone()).ok_or_else(|| format!("{path} does not read"));
    let there = |paths: Vec<String>, of: fn(&str) -> bool| paths.into_iter().filter(move |p| of(p) && all.files.at(p).is_some());
    let first = imported(widget)?;
    let materials: BTreeSet<_> = there(first.clone(), material).collect();
    let mut textures: BTreeSet<_> = there(first, texture).collect();
    for m in &materials {
        textures.extend(there(imported(m)?, texture));
    }
    let materials: Vec<_> = materials.par_iter().map(|p| Ok(format!("{}:{}", json!(named(p)?), all.page(p, &UNSEEN)?))).collect::<Res<_>>()?;
    let textures: Vec<_> = textures.par_iter().map(|p| Ok((named(p)?, crate::xtra_preview_texture::picture(all, p)?.png()?))).collect::<Res<_>>()?;
    let sizes: Vec<_> = textures.iter().map(|(name, png)| (name, png.len())).collect();
    let about = format!("{{\"widget\":{},\"materials\":{{{}}},\"textures\":{}}}", all.page(widget, &UNSEEN)?, materials.join(","), json!(sizes));
    let mut out = u32::try_from(about.len()).map_err(|e| e.to_string())?.to_le_bytes().to_vec();
    out.extend(about.into_bytes());
    textures.iter().for_each(|(_, png)| out.extend(png));
    Ok(out)
}

fn read_mod(paks: PathBuf, usmap: PathBuf, files: &[PathBuf], widget: &str) -> Res<Vec<u8>> {
    let reader = crate::xtra_preview_read::Reader::new(paks, usmap, PathBuf::new(), PathBuf::new());
    let (game, layouts) = reader.game()?;
    read(&Assets::over(game, mod_files(files, &crate::xtra_iostore_read::aes_key())?, layouts), widget)
}

/// Nothing: the switch is off, or it does not read in full here and the caller reads it as before.
#[tauri::command]
pub async fn xtra_ko_read(mod_path: String, state: State<'_, Arc<std::sync::Mutex<AppState>>>) -> Result<tauri::ipc::Response, String> {
    let none = || Ok(tauri::ipc::Response::new(Vec::new()));
    if !crate::xtra_preview_read::enabled() {
        return none();
    }
    let _open = crate::xtra_vfx::preview_open();
    let (Some(usmap), Some((utoc, assets))) = (crate::xtra_previews::app_usmap(), crate::xtra_ko::mod_assets(&mod_path).await) else { return none() };
    let Some(widget) = assets.iter().find(|a| crate::xtra_ko::is_ko_widget(a)).filter(|_| crate::xtra_ko::is_ko_only(&assets)).cloned() else { return none() };
    let paks = crate::xtra_ko::paks(&state)?;
    let files = [Path::new(&mod_path).to_path_buf(), utoc];
    let read = tauri::async_runtime::spawn_blocking(move || read_mod(paks, usmap, &files, &widget)).await.map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(read.unwrap_or_else(|e| {
        log::info!("[Previews] a KO prompt is read the longer way: {e}");
        Vec::new()
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the game's files"]
    fn every_prompt_of_the_game_reads() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let all = crate::xtra_preview_json::tests::assets(&var("RX_PAKS"), &var("RX_USMAP"), &[]);
        let widgets: BTreeSet<String> = all.files.game.containers().iter().filter_map(|c| c.files()).flatten().map(|f| f.raw).filter(|p| crate::xtra_ko::is_ko_widget(p)).collect();
        let (mut read_all, mut bad) = (0, Vec::new());
        for w in &widgets {
            let start = std::time::Instant::now();
            match read(&all, w) {
                Ok(b) => {
                    read_all += 1;
                    let leaf = w.rsplit('/').next().unwrap().trim_end_matches(".uasset");
                    println!("{leaf} {} bytes in {:?}", b.len(), start.elapsed());
                    std::fs::write(var("RX_DUMP").join(format!("{leaf}.ko")), b).unwrap();
                }
                Err(e) => bad.push(format!("{w}: {e}")),
            }
        }
        println!("{read_all} of {} prompts read", widgets.len());
        assert!(bad.is_empty() && read_all > 0, "{bad:#?}");
    }

    #[test]
    fn only_the_prompts_own_parts_are_taken() {
        assert!(material("/Game/Marvel/UI/Materials/Battle/Kill/MI_A") && !material("/Game/Marvel/UI/Materials/M_A") && !material("/Game/Marvel/VFX/MI_A"));
        assert!(texture("/Game/Marvel/UI/Textures/Battle/T") && !texture("/Game/Marvel/UI/Materials/MI_A"));
    }
}
