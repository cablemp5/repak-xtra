//! The Mod Updater's material JSON as raw bytes over the IPC bridge (never an escaped string that is parsed twice),
//! with the file work off the async workers. The frontend decodes once (custom/vfx/jsonFile.ts).

use crate::vfx_updater::file_ops::{read_json_file, write_json_file};
use std::path::Path;

/// The file's bytes (BOM stripped), as the raw response body.
pub async fn read(path: String) -> Result<tauri::ipc::Response, String> {
    crate::blocking(move || read_json_file(&path)).await.map(tauri::ipc::Response::new)
}

/// The raw request body written to the file named in the `path` header (URL-encoded).
pub async fn write(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("Not a JSON file".into()) };
    let path = request.headers().get("path").and_then(|v| v.to_str().ok()).and_then(|v| urlencoding::decode(v).ok()).map(|v| v.into_owned()).unwrap_or_default();
    if path.is_empty() {
        return Err("Not a JSON file".into());
    }
    let bytes = bytes.clone(); // the body is borrowed from the request, which cannot cross the blocking call
    crate::blocking(move || write_checked(&path, &bytes)).await
}

/// The write every caller makes: never into a game file the lock guards.
pub fn write_checked(path: &str, bytes: &[u8]) -> Result<(), String> {
    crate::xtra_lock::output(Path::new(path)).map_err(crate::xtra_lock::plain)?;
    write_json_file(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// what the String commands did before: read_to_string, BOM drained, and the JS string written as its UTF-8 bytes
    fn old_read(path: &Path) -> Result<String, String> {
        let mut content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if content.starts_with('\u{FEFF}') {
            content.drain(..'\u{FEFF}'.len_utf8());
        }
        Ok(content)
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("xtra-json-bytes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn bytes_read_and_written_match_the_string_commands() {
        let d = dir("same");
        let sample = "{\"Name\":\"Glow\",\"Value\":1.5,\"Text\":\"caf\u{e9} \u{1F3AE} \\u00e9\"}\n";
        for (i, raw) in [sample.to_string(), format!("\u{FEFF}{sample}"), String::new()].iter().enumerate() {
            let p = d.join(format!("in{i}.json"));
            std::fs::write(&p, raw).unwrap();
            let old = old_read(&p).unwrap();
            let new = read_json_file(p.to_str().unwrap()).unwrap();
            assert_eq!(old.as_bytes(), new.as_slice(), "the same contents, BOM gone");
            // the write: old wrote the string, new writes the bytes the frontend encoded from it
            let (a, b) = (d.join(format!("a{i}.json")), d.join(format!("b{i}.json")));
            std::fs::write(&a, old.as_bytes()).unwrap();
            write_json_file(b.to_str().unwrap(), &new).unwrap();
            assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap(), "byte-identical files");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_is_not_utf8_is_refused_like_before() {
        let d = dir("bad");
        let p = d.join("bad.json");
        std::fs::write(&p, [b'{', 0xFF, 0xFE, b'}']).unwrap();
        assert!(old_read(&p).is_err());
        let e = read_json_file(p.to_str().unwrap()).unwrap_err();
        assert!(e.contains("Failed to read JSON file"), "{e}");
        assert!(read_json_file(d.join("missing.json").to_str().unwrap()).unwrap_err().contains("Failed to read JSON file"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Gate on a real material (REPAKXTRA_JSON): the old String path and the new bytes path write the same file.
    /// The old path is what a frontend invoke did: the String went over as JSON and came back as a String to write.
    #[test]
    #[ignore]
    fn a_real_material_round_trips_to_the_same_bytes() {
        let src = std::env::var("REPAKXTRA_JSON").expect("REPAKXTRA_JSON: a material JSON file");
        let d = dir("real");
        let old_text = old_read(Path::new(&src)).unwrap();
        let wire_old = serde_json::to_string(&old_text).unwrap(); // what the String command answered
        let seen_by_js: String = serde_json::from_str(&wire_old).unwrap();
        let rewritten = serde_json::to_string(&serde_json::from_str::<serde_json::Value>(&seen_by_js).unwrap()).unwrap(); // JSON.parse then JSON.stringify
        let args_old = serde_json::to_string(&serde_json::json!({ "path": "x", "content": rewritten })).unwrap(); // the old write's arguments
        let back: serde_json::Value = serde_json::from_str(&args_old).unwrap();
        let (a, b) = (d.join("old.json"), d.join("new.json"));
        std::fs::write(&a, back["content"].as_str().unwrap()).unwrap();

        let new_bytes = read_json_file(&src).unwrap(); // the raw response
        let parsed: serde_json::Value = serde_json::from_slice(&new_bytes).unwrap();
        write_json_file(b.to_str().unwrap(), serde_json::to_string(&parsed).unwrap().as_bytes()).unwrap();
        assert_eq!(old_text.as_bytes(), new_bytes.as_slice(), "the read is the same text");
        let (x, y) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert_eq!(x.len(), y.len());
        assert!(x == y, "the written files differ");
        println!("ROUNDTRIP_OK bytes={}", x.len());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Bench, the Rust half of one material round trip (REPAKXTRA_JSON): the read command's answer built, then the write
    /// command's body taken and written. Prints one line. No IPC: the webview's own encode and decode are bench-json-frontend.mjs.
    #[test]
    #[ignore]
    fn bench_json_round_trip() {
        let src = std::env::var("REPAKXTRA_JSON").expect("REPAKXTRA_JSON: a material JSON file");
        let out = std::env::temp_dir().join(format!("xtra-json-bench-{}.json", std::process::id()));
        // the body the webview would send, made before the clock starts
        let text = String::from_utf8(read_json_file(&src).unwrap()).unwrap();
        let body: Vec<u8> = text.as_bytes().to_vec();
        let t = std::time::Instant::now();
        let answer = read_json_file(&src).unwrap(); // the response body, as is
        let ms_read = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        let owned = body.clone(); // the request body crossing the blocking call
        write_json_file(out.to_str().unwrap(), &owned).unwrap();
        let ms_write = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(std::fs::read(&out).unwrap(), answer);
        let _ = std::fs::remove_file(&out);
        println!("BENCH_RUST read_ms={ms_read:.2} write_ms={ms_write:.2} total_ms={:.2} bytes={}", ms_read + ms_write, answer.len());
    }

    /// Makes bench materials: converts the materials of mods to JSON through the Updater's own steps, and lists their sizes.
    /// REPAKXTRA_PAKS (the game's Paks folder), REPAKXTRA_USMAP, REPAKXTRA_MODS (.utoc paths joined by ;), REPAKXTRA_OUT.
    #[test]
    #[ignore]
    fn make_bench_materials() {
        use crate::vfx_updater::{pipeline, progress::NoOpProgressSink};
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"));
        let (paks, usmap, out) = (env("REPAKXTRA_PAKS"), env("REPAKXTRA_USMAP"), std::path::PathBuf::from(env("REPAKXTRA_OUT")));
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let tool = std::path::PathBuf::from(uasset_toolkit::native_library_path().unwrap());
        let sink = &NoOpProgressSink;
        rt.block_on(async {
            crate::vfx_updater::uasset_tool::ensure_vfx_uat_session(&tool).await.unwrap();
            for (i, m) in env("REPAKXTRA_MODS").split(';').filter(|m| !m.is_empty()).enumerate() {
                let (ex, js) = (out.join(format!("m{i}-uasset")), out.join(format!("m{i}-json")));
                let got = pipeline::step_extract_mod_assets(&tool, &paks, m, ex.to_str().unwrap(), sink).await;
                println!("MOD {m}: extracted {:?}", got.as_ref().map(|g| g.len()));
                if got.is_err() { continue; }
                let json = pipeline::step_convert_mod_to_json(&tool, &usmap, ex.to_str().unwrap(), js.to_str().unwrap(), sink).await;
                for f in json.unwrap_or_default() {
                    println!("JSON {} {}", std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0), f);
                }
            }
        });
    }

    #[test]
    fn a_write_makes_its_folder() {
        let d = dir("mk");
        let p = d.join("a").join("b").join("m.json");
        write_json_file(p.to_str().unwrap(), b"{}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
