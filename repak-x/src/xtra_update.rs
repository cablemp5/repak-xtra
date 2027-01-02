//! repakxtra: the self-updater reads the release list, not releases/latest, since preview kit releases share the repo

const RELEASES: &str = "https://api.github.com/repos/cablemp5/repak-xtra/releases?per_page=30";
const ASSETS: &str = "https://github.com/cablemp5/repak-xtra/releases/download/";

/// shortcut: a fixture build (RX_FIXTURE_URL at compile time, this PC's loopback only) reads a local release server, for the update move test. build.ps1 refuses it for a release
fn fixture() -> Option<&'static str> {
    option_env!("RX_FIXTURE_URL").filter(|u| loopback(u))
}

/// This PC's own test server only: http, 127.0.0.1 and a port, no user name that would send it elsewhere.
fn loopback(u: &str) -> bool {
    reqwest::Url::parse(u).is_ok_and(|p| {
        p.scheme() == "http" && p.host_str() == Some("127.0.0.1") && p.port().is_some() && p.username().is_empty() && p.password().is_none() && p.path() == "/"
    })
}

fn releases_url() -> String {
    fixture().map_or(RELEASES.into(), |u| format!("{u}/releases"))
}

/// Where this edition's release files download from: download_update fetches nothing else.
pub fn asset_prefix() -> String {
    fixture().map_or(ASSETS.into(), |u| format!("{u}/download/"))
}

/// repakxtra's version, read from the frontend's custom/version.ts so it is bumped in one place.
pub fn version() -> &'static str {
    const SRC: &str = include_str!("custom/version.ts");
    SRC.split("REPAKXTRA_VERSION = '").nth(1).and_then(|s| s.split('\'').next()).unwrap_or("0.0.0")
}

fn asset<'a>(release: &'a serde_json::Value, version: &semver::Version) -> Option<&'a serde_json::Value> {
    named(release, &crate::xtra_edition::asset_name(version))
}

fn named<'a>(release: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    release["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(name) && a["browser_download_url"].as_str().is_some())
}

/// a release copy downloads its installer when the release has one, else the zip, which every release keeps
fn download<'a>(release: &'a serde_json::Value, version: &semver::Version, installs: bool) -> Option<&'a serde_json::Value> {
    installs.then(|| named(release, &crate::xtra_edition::setup_name(version))).flatten().or_else(|| asset(release, version))
}

/// Only this edition's tags and exact Windows asset names qualify. A partly uploaded release is skipped.
fn newest(list: &[serde_json::Value]) -> Option<(semver::Version, &serde_json::Value)> {
    list.iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false))
        .filter_map(|r| {
            let version = semver::Version::parse(r["tag_name"].as_str()?.strip_prefix(crate::xtra_edition::TAG_PREFIX)?).ok()?;
            asset(r, &version)?;
            Some((version, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
}

pub fn newest_version(list: &[serde_json::Value]) -> Option<semver::Version> { newest(list).map(|(v, _)| v) }

/// gives up after 15 s to connect or 60 s with no data, but has no total limit so big files still finish
pub fn download_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap_or_default()
}

pub const CANCELLED: &str = "The download was cancelled.";

/// One update download at a time. A cancelled one has let go of its file before anything else touches the folder.
pub struct Downloads {
    stop: std::sync::Mutex<Option<std::sync::Arc<tokio::sync::Notify>>>,
    going: tokio::sync::Mutex<()>,
}

pub static DOWNLOADS: Downloads = Downloads::new();

impl Downloads {
    pub const fn new() -> Self {
        Self { stop: std::sync::Mutex::new(None), going: tokio::sync::Mutex::const_new(()) }
    }

    fn tell(&self, next: Option<std::sync::Arc<tokio::sync::Notify>>) {
        if let Some(before) = std::mem::replace(&mut *self.stop.lock().unwrap_or_else(|e| e.into_inner()), next) { before.notify_one() }
    }

    /// Runs `work` after the download before it was stopped and has ended.
    pub async fn run<T>(&self, work: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
        let mine = std::sync::Arc::new(tokio::sync::Notify::new());
        self.tell(Some(mine.clone()));
        let _turn = self.going.lock().await;
        tokio::select! {
            biased;
            () = mine.notified() => Err(CANCELLED.into()),
            out = work => out,
        }
    }

    /// Stops the running download and waits until it has ended. None starts while the answer is held.
    pub async fn stop(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.tell(None);
        self.going.lock().await
    }
}

/// A download's file, removed when this is dropped before `keep`: failed, cut off, or cancelled.
pub struct Partial(Option<std::path::PathBuf>);

impl Partial {
    pub fn new(path: &std::path::Path) -> Self { Self(Some(path.to_path_buf())) }
    pub fn keep(mut self) { self.0 = None }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(p) = &self.0 { let _ = std::fs::remove_file(p); }
    }
}

/// The release an update asset URL belongs to (".../releases/download/v0.81.3/<zip>"), when its tag is this edition's.
pub fn asset_version(asset_url: &str, prefix: &str) -> Option<semver::Version> {
    semver::Version::parse(asset_url.strip_prefix(prefix)?.split('/').next()?.strip_prefix(crate::xtra_edition::TAG_PREFIX)?).ok()
}

/// An update may not go back to an older version unless the user asked for that one.
pub fn allowed_version(update: &semver::Version, current: &semver::Version, allow_older: bool) -> Result<(), String> {
    if update < current && !allow_older {
        return Err(format!("v{update} is older than this version (v{current}), so it was not downloaded."));
    }
    Ok(())
}

pub async fn releases() -> Result<Vec<serde_json::Value>, String> {
    let res = download_client()
        .get(releases_url())
        .header("User-Agent", "repakxtra")
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("GitHub returned {}", res.status()));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// This exact version's installer (url, name), only when its release publishes the signed checksum beside it. Never a newer one, never the zip.
pub fn exact_setup(list: &[serde_json::Value], version: &semver::Version) -> Option<(String, String)> {
    let tag = format!("{}{version}", crate::xtra_edition::TAG_PREFIX);
    let r = list.iter().find(|r| !r["draft"].as_bool().unwrap_or(false) && r["tag_name"].as_str() == Some(tag.as_str()))?;
    let name = crate::xtra_edition::setup_name(version);
    let url = named(r, &name)?["browser_download_url"].as_str()?.to_string();
    (named(r, &format!("{name}.sha256")).is_some() && named(r, &format!("{name}.sha256.sig")).is_some()).then_some((url, name))
}

/// The newest release when it is newer than this build, with its app zip (never the preview kit's).
pub async fn check() -> Result<Option<crate::UpdateInfo>, String> {
    crate::ui_log::info("Update", "Checking for a newer repakxtra release...");
    let list = releases().await?;
    let current = semver::Version::parse(version()).map_err(|e| e.to_string())?;
    let Some((latest, r)) = newest(&list).filter(|(v, _)| *v > current) else {
        crate::ui_log::success("Update", format!("repakxtra v{current} is up to date"));
        return Ok(None);
    };
    let zip = download(r, &latest, crate::xtra_updater::installs_itself());
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    crate::ui_log::warn("Update", format!("Update available: v{latest} (running v{current})"));
    Ok(Some(crate::UpdateInfo {
        latest: latest.to_string(),
        url: text(&r["html_url"]).unwrap_or_default(),
        asset_url: zip.and_then(|x| text(&x["browser_download_url"])),
        asset_name: zip.and_then(|x| text(&x["name"])),
        changelog: text(&r["body"]),
    }))
}

/// must be a zip with the app at its root or in one top folder, else the updater only restarts the old version
pub fn check_update_zip(path: &std::path::Path) -> Result<(), String> {
    const HELP: &str = "Nothing was changed: download the release from github.com/cablemp5/repak-xtra/releases instead.";
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open the downloaded update: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("The downloaded update is not a zip ({e}). {HELP}"))?;
    let has_app = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().map(|f| f.name().trim_end_matches('/').to_lowercase()))
        .any(|n| n.ends_with(".exe") && n.matches('/').count() <= 1);
    if !has_app { return Err(format!("The downloaded update holds no app (.exe). {HELP}")); }
    let mut markers = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().to_string();
        if name == "edition.json" || (name.ends_with("/edition.json") && name.matches('/').count() == 1) {
            use std::io::Read;
            let mut text = String::new();
            f.by_ref().take(4096).read_to_string(&mut text).map_err(|e| e.to_string())?;
            markers.push(serde_json::from_str::<serde_json::Value>(&text).map_err(|e| format!("Invalid update edition: {e}"))?);
        }
    }
    if markers.len() != 1 || markers[0]["edition"].as_str() != Some(crate::xtra_edition::NAME) {
        return Err(format!("This update is not for the {} edition. Nothing was changed.", crate::xtra_edition::NAME));
    }
    Ok(())
}

/// The offline release key's public halves as (key id, uncompressed P-256 point hex). A stolen GitHub login cannot sign.
/// `node repak-x/scripts/release-sign.mjs keygen <path>` prints a new entry.
const RELEASE_KEYS: &[(&str, &str)] = &[
    ("b137f6678ed2a96b", "0428572bfedbe5f9f091f62a3d1ad94dcf7061db7105217b954aaa2ef2a4d5b872461e29d8492d2a5ef55f1757e78eb3fcaeb2b78195e1b1ef6b34f3e44dd82dc6"),
];

pub const NO_CHECKSUM: &str = "This release publishes no checksum, so the download was not used. Nothing was changed.";
pub const NOT_SIGNED: &str = "This update is not signed, so it was not used. Nothing was changed.";
pub const WRONG_KEY: &str = "This update's signature is not from the release key, so it was not used. Nothing was changed.";
pub const MISMATCH: &str = "The download does not match its published checksum. Nothing was changed. Try again.";

/// the release answered, and its checksum or signature is missing or wrong, or the file is not the one it signs
pub fn refused(e: &str) -> bool {
    [NO_CHECKSUM, NOT_SIGNED, WRONG_KEY, MISMATCH].contains(&e)
}

/// `sig` is the .sha256.sig file ("<key id> <base64 signature>"), checked over the exact bytes of the .sha256 file
fn check_signature(sum: &[u8], sig: Option<&str>, keys: &[(&str, &str)]) -> Result<(), String> {
    use base64::Engine;
    let sig = sig.ok_or(NOT_SIGNED)?;
    let wrong = WRONG_KEY;
    let (id, b64) = sig.trim().split_once(' ').ok_or(wrong)?;
    let public = keys.iter().find(|(k, _)| *k == id).and_then(|(_, hex)| {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>()
    }).ok_or(wrong)?;
    let sig = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| wrong)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, public).verify(sum, &sig).map_err(|_| wrong)?;
    Ok(())
}

/// the asset's .sha256 text, only when its .sha256.sig checks out against the release key
pub async fn signed_sum(client: &reqwest::Client, asset_url: &str) -> Result<String, String> {
    let res = client.get(format!("{asset_url}.sha256")).header("User-Agent", "repakxtra").send().await
        .map_err(|e| format!("Could not download the checksum: {e}"))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(NO_CHECKSUM.into());
    }
    if !res.status().is_success() {
        return Err(format!("Could not download the checksum: GitHub returned {}", res.status()));
    }
    let sum = res.bytes().await.map_err(|e| format!("Could not read the checksum: {e}"))?;
    let res = client.get(format!("{asset_url}.sha256.sig")).header("User-Agent", "repakxtra").send().await
        .map_err(|e| format!("Could not download the signature: {e}"))?;
    let sig = match res.status() {
        reqwest::StatusCode::NOT_FOUND => None,
        s if s.is_success() => Some(res.text().await.map_err(|e| format!("Could not read the signature: {e}"))?),
        s => return Err(format!("Could not download the signature: GitHub returned {s}")),
    };
    // a fixture build also trusts its throwaway key ("<id> <hex>"), and only reads the loopback server signed with it
    let test_key = fixture().and(option_env!("RX_FIXTURE_KEY")).and_then(|k| k.split_once(' '));
    check_signature(&sum, sig.as_deref(), &[RELEASE_KEYS, test_key.as_slice()].concat())?;
    String::from_utf8(sum.to_vec()).map_err(|_| "The update's published checksum is unreadable. Nothing was changed.".into())
}

/// the download must match the release's <zip>.sha256 file ("<hex>  <name>"), and that file must carry the release key's signature
pub async fn verify_checksum(client: &reqwest::Client, asset_url: &str, path: &std::path::Path) -> Result<String, String> {
    let text = signed_sum(client, asset_url).await?;
    let name = asset_url.rsplit('/').next().unwrap_or_default(); // the published name (a kit is saved under another)
    let expected = parse_sha256(&text, name)?;
    let path = path.to_path_buf();
    let actual = tokio::task::spawn_blocking(move || sha256_file(&path)).await.map_err(|e| e.to_string())??;
    if expected != actual {
        return Err(MISMATCH.into());
    }
    crate::ui_log::info("Update", "Download matches the release's signed checksum");
    Ok(expected)
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).map_err(|e| e.to_string())?, &mut hasher).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// reads the digest for file_name from a .sha256 file in any common layout, skipping lines for other files
pub fn parse_sha256(text: &str, file_name: &str) -> Result<String, String> {
    const UNREADABLE: &str = "The update's published checksum is unreadable. Nothing was changed.";
    let mut other = false;
    for line in text.lines() {
        let tokens: Vec<&str> = line.split(|c: char| c.is_whitespace() || "():=".contains(c)).filter(|t| !t.is_empty()).collect();
        let (digests, names): (Vec<&str>, Vec<&str>) = tokens.iter().map(|t| t.trim_start_matches('*'))
            .filter(|t| !t.eq_ignore_ascii_case("sha256") && !t.eq_ignore_ascii_case("sha-256"))
            .partition(|t| t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit()));
        if digests.len() != 1 { continue }
        let base = |n: &str| n.rsplit(['/', '\\']).next().unwrap_or(n).eq_ignore_ascii_case(file_name);
        if names.is_empty() || names.iter().any(|n| base(n)) { return Ok(digests[0].to_ascii_lowercase()) }
        other = true;
    }
    Err(if other { "The update's published checksum is for another file. Nothing was changed.".into() } else { UNREADABLE.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_cancelled_or_replaced_download_has_ended_and_left_no_file() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static OPEN: AtomicUsize = AtomicUsize::new(0);
        struct Going;
        impl Drop for Going { fn drop(&mut self) { OPEN.fetch_sub(1, SeqCst); } }
        async fn download(path: std::path::PathBuf, ends: bool) -> Result<u8, String> {
            assert_eq!(OPEN.fetch_add(1, SeqCst), 0, "never two at once");
            let _going = Going;
            let partial = Partial::new(&path);
            std::fs::write(&path, b"half").unwrap();
            if !ends { std::future::pending::<()>().await }
            partial.keep();
            Ok(1)
        }
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        let all: &'static Downloads = Box::leak(Box::new(Downloads::new()));
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let begun = |n: &'static str| { let p = at(n); async move { while !p.exists() { tokio::task::yield_now().await } } };
            let first = tokio::spawn(all.run(download(at("first"), false)));
            begun("first").await;
            let second = tokio::spawn(all.run(download(at("second"), false)));
            begun("second").await;
            assert_eq!(first.await.unwrap(), Err(CANCELLED.to_string()));
            assert!(!at("first").exists() && at("second").exists());
            let held = all.stop().await;
            assert!(!at("second").exists(), "gone by the time the cancel answers");
            assert_eq!(second.await.unwrap(), Err(CANCELLED.to_string()));
            drop(held);
            assert_eq!(all.run(download(at("third"), true)).await, Ok(1), "a cancel never reaches the next one");
            drop(all.stop().await);
            assert!(at("third").exists(), "a finished one is not its to remove");
        });
    }

    mod legacy {
        include!("../tests/fixtures/legacy_update.rs");
    }

    #[test]
    fn refusals_keep_the_words_the_kit_toast_matches() {
        // previewKit.tsx refusedKit drops the Download manually action on these
        for (e, words) in [(NO_CHECKSUM, "publishes no checksum"), (NOT_SIGNED, "is not signed"), (WRONG_KEY, "not from the release key"), (MISMATCH, "does not match its published checksum")] {
            assert!(e.contains(words) && refused(e), "{e}");
        }
        assert!(!refused("Could not download the signature: GitHub returned 502 Bad Gateway"));
    }

    #[test]
    fn an_update_never_goes_back_unless_asked() {
        let p = "https://github.com/cablemp5/repak-xtra/releases/download/";
        let v = |s| semver::Version::parse(s).unwrap();
        assert_eq!(asset_version(&format!("{p}{}0.81.3/x.zip", crate::xtra_edition::TAG_PREFIX), p), Some(v("0.81.3")), "this edition's tag");
        assert_eq!(asset_version(&format!("{p}kit-v19/kit.zip"), p), None, "not an app tag");
        assert_eq!(asset_version("https://example.com/v9.9.9/x.zip", p), None);
        assert!(allowed_version(&v("0.82.0"), &v("0.81.3"), false).is_ok());
        assert!(allowed_version(&v("0.81.3"), &v("0.81.3"), false).is_ok(), "the same version again is a reinstall");
        assert!(allowed_version(&v("0.80.0"), &v("0.81.3"), false).is_err());
        assert!(allowed_version(&v("0.80.0"), &v("0.81.3"), true).is_ok(), "asked for");
    }

    #[test]
    fn existing_users_update_to_standard_and_never_another_channel() {
        let list = serde_json::json!([
            {"tag_name": "other-channel-v99.0.0", "prerelease": true, "assets": [
                {"name": "repak-xtra-other-v99.0.0-windows.zip", "browser_download_url": "https://example.com/other.zip"}
            ]},
            {"tag_name": "v0.26.0", "assets": [
                {"name": "repak-xtra-standard-v0.26.0-windows.zip.sha256"},
                {"name": "repak-xtra-standard-v0.26.0-windows.zip", "browser_download_url": "https://example.com/standard.zip"}
            ]},
            {"tag_name": "preview-kit-v100", "assets": [{"name": "preview-kit.zip"}]}
        ]);
        let list = list.as_array().unwrap();
        let (version, release) = legacy::newest(list).unwrap();
        assert!(version > semver::Version::parse("0.25.0").unwrap());
        assert_eq!(release["tag_name"], "v0.26.0");
        assert_eq!(legacy::asset(release).unwrap()["browser_download_url"], "https://example.com/standard.zip");
        assert_eq!(newest(list).unwrap().0, version, "after migration, Standard stays on the same channel");
    }

    #[test]
    fn standard_zip_is_accepted_by_the_old_updater() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repak-xtra-standard-v0.26.0-windows.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in [
            ("repakxtra.exe", &b"standard app"[..]),
            ("UAssetTool.dll", &b"tool"[..]),
            ("uassettool-cli.exe", &b"cli"[..]),
            ("data/character_data.json", &b"{}"[..]),
            ("edition.json", &b"{\"edition\":\"standard\"}"[..]),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        legacy::check_update_zip(&path).unwrap();
        check_update_zip(&path).unwrap();
    }

    #[test]
    fn only_a_zip_with_the_app_is_applied() {
        let dir = std::env::temp_dir().join(format!("update-zip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_of = |name: &str, entries: &[&str]| {
            let p = dir.join(name);
            let mut w = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            for e in entries {
                w.start_file(*e, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(b"x").unwrap();
            }
            w.start_file("edition.json", zip::write::SimpleFileOptions::default()).unwrap();
            write!(w, "{{\"edition\":\"{}\"}}", crate::xtra_edition::NAME).unwrap();
            w.finish().unwrap();
            p
        };
        assert!(check_update_zip(&zip_of("ok.zip", &["repakxtra.exe", "UAssetTool.dll", "data/character_data.json"])).is_ok());
        assert!(check_update_zip(&zip_of("nested.zip", &["repakxtra/repakxtra.exe"])).is_ok(), "one top folder is fine");
        assert!(check_update_zip(&zip_of("noapp.zip", &["data/character_data.json"])).is_err(), "no exe");
        assert!(check_update_zip(&zip_of("deep.zip", &["a/b/repakxtra.exe"])).is_err(), "too deep to be copied over the app");
        let tar = dir.join("tar.zip"); // what GNU tar wrote: a tar archive named .zip
        std::fs::write(&tar, [b"repakxtra.exe".as_slice(), &[0u8; 244], b"ustar  \0"].concat()).unwrap();
        assert!(check_update_zip(&tar).unwrap_err().contains("not a zip"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn published_checksums_are_read_in_every_common_format() {
        let sum = "ab".repeat(32);
        let zip = "repak-xtra-standard-v1.0.0-windows.zip";
        let ok = |text: String| parse_sha256(&text, zip);
        assert_eq!(ok(sum.clone()).unwrap(), sum, "bare digest");
        assert_eq!(ok(format!("{sum}\n")).unwrap(), sum);
        assert_eq!(ok(format!("{sum}  {zip}\n")).unwrap(), sum, "sha256sum and build.ps1");
        assert_eq!(ok(format!("{sum} *{zip}")).unwrap(), sum, "sha256sum binary mode");
        assert_eq!(ok(format!("{}: {sum}", zip.to_uppercase())).unwrap(), sum, "NAME: digest, any case");
        assert_eq!(ok(format!("SHA256 ({zip}) = {sum}")).unwrap(), sum, "BSD tag");
        assert_eq!(ok(format!("{}  dist/{zip}", sum.to_uppercase())).unwrap(), sum, "upper case digest, folder before the name");
        assert_eq!(ok(format!("{}  other.zip\n{sum}  {zip}", "cd".repeat(32))).unwrap(), sum, "the line for this file");
        assert!(ok(format!("{sum}  repak-xtra-standard-v0.9.0-windows.zip")).unwrap_err().contains("another file"));
        assert!(ok("<html>Not Found</html>".into()).unwrap_err().contains("unreadable"));
        assert!(ok(format!("{}  {zip}", &sum[..63])).unwrap_err().contains("unreadable"), "one digit short");
        assert!(ok(format!("{sum}{sum}")).is_err(), "two digests run together");
        assert!(ok(String::new()).is_err());
    }


    // Signed by `release-sign.mjs sign` with a throwaway key, so these also prove the script's format
    const SUM: &str = "abababababababababababababababababababababababababababababababab  repak-xtra-standard-v1.0.0-windows.zip\n";
    const SIG: &str = "d6eab780fd751d1f tsY19z36W3j816Fuza5gnRkleo4+TjQVrN/sgDeiHaKsfYqmiq599yryuQgxG+U1LYy5SRtja9D01T7UimuhhA==\n";
    const KEYS: &[(&str, &str)] = &[("d6eab780fd751d1f", "0431c5c245935cd099e79e5f66a4bdb9b6eba825f1dd72daf43d6d2d22bacbcdcf18cbfd4eb33caf76e60e1944e4fd803fafdd5346c442ebf7cd40d2d60458cd32")];

    #[test]
    fn a_signed_checksum_is_accepted() {
        check_signature(SUM.as_bytes(), Some(SIG), KEYS).unwrap();
    }

    #[test]
    fn a_tampered_checksum_is_refused() {
        let other = SUM.replacen("ab", "cd", 1);
        assert!(check_signature(other.as_bytes(), Some(SIG), KEYS).unwrap_err().contains("not from the release key"));
        assert!(check_signature(SUM.trim_end().as_bytes(), Some(SIG), KEYS).is_err(), "the exact bytes are signed");
    }

    #[test]
    fn a_missing_signature_is_refused() {
        assert_eq!(check_signature(SUM.as_bytes(), None, KEYS).unwrap_err(), "This update is not signed, so it was not used. Nothing was changed.");
        assert!(check_signature(SUM.as_bytes(), Some(""), KEYS).is_err());
        assert!(check_signature(SUM.as_bytes(), Some("<html>Not Found</html>"), KEYS).is_err());
    }

    #[test]
    fn an_unknown_key_id_is_refused() {
        let other = SIG.replacen("d6eab780fd751d1f", "0000000000000000", 1);
        assert!(check_signature(SUM.as_bytes(), Some(&other), KEYS).unwrap_err().contains("not from the release key"));
        assert!(check_signature(SUM.as_bytes(), Some(SIG), &[]).is_err(), "no keys");
    }

    #[test]
    fn release_keys_are_p256_points() {
        assert!(!RELEASE_KEYS.is_empty());
        for (id, hex) in RELEASE_KEYS {
            assert!(id.len() == 16 && hex.len() == 130 && hex.starts_with("04"), "{id}");
        }
    }

    #[test]
    fn the_shipped_key_accepts_a_release_key_signature() {
        let sig = "b137f6678ed2a96b 2fxCqbPX57oHJUeqUDn9C3oCsdtaK7TSYnMoxHsc4V3PDDiXO7sm64jnLAmZBFJV1pNroxshUFhpkoiC5BQv/g==\n";
        check_signature(b"repakxtra release key check", Some(sig), RELEASE_KEYS).unwrap();
    }

    #[test]
    fn a_release_copy_takes_the_installer_and_others_the_zip() {
        let v = semver::Version::parse("1.2.0").unwrap();
        let (zip, setup) = (crate::xtra_edition::asset_name(&v), crate::xtra_edition::setup_name(&v));
        let both = serde_json::json!({"tag_name": "v1.2.0", "assets": [
            {"name": zip, "browser_download_url": "https://example.com/app.zip"},
            {"name": setup, "browser_download_url": "https://example.com/setup.exe"}
        ]});
        assert_eq!(download(&both, &v, true).unwrap()["name"], setup.as_str());
        assert_eq!(download(&both, &v, false).unwrap()["name"], zip.as_str(), "dev and test copies keep the zip");
        let zip_only = serde_json::json!({"tag_name": "v1.2.0", "assets": [{"name": zip, "browser_download_url": "https://example.com/app.zip"}]});
        assert_eq!(download(&zip_only, &v, true).unwrap()["name"], zip.as_str(), "a release without an installer still updates");
        assert!(setup.ends_with("-setup.exe"), "apply_update routes it by this ending");
    }

    #[test]
    fn the_move_takes_only_this_versions_signed_installer() {
        let v = semver::Version::parse("1.0.3").unwrap();
        let setup = crate::xtra_edition::setup_name(&v);
        let tag = format!("{}{v}", crate::xtra_edition::TAG_PREFIX);
        let release = |tag: &str, names: &[String]| serde_json::json!({"tag_name": tag, "assets":
            names.iter().map(|n| serde_json::json!({"name": n, "browser_download_url": format!("https://example.com/{n}")})).collect::<Vec<_>>()});
        let full = [setup.clone(), format!("{setup}.sha256"), format!("{setup}.sha256.sig"), crate::xtra_edition::asset_name(&v)];
        let newer = semver::Version::parse("1.0.4").unwrap();
        let list = vec![release(&format!("{}{newer}", crate::xtra_edition::TAG_PREFIX), &[crate::xtra_edition::setup_name(&newer)]), release(&tag, &full)];
        assert_eq!(exact_setup(&list, &v), Some((format!("https://example.com/{setup}"), setup.clone())), "this version even when a newer one exists");
        assert_eq!(exact_setup(&[release(&tag, &full[..2])], &v), None, "no signature");
        assert_eq!(exact_setup(&[release(&tag, &[full[0].clone(), full[2].clone()])], &v), None, "no checksum");
        assert_eq!(exact_setup(&[release(&tag, &full[1..])], &v), None, "only the zip: never a fallback");
        let mut draft = release(&tag, &full);
        draft["draft"] = true.into();
        assert_eq!(exact_setup(&[draft], &v), None);
    }

    #[test]
    fn a_release_build_never_reads_a_fixture_server() {
        if option_env!("RX_FIXTURE_URL").is_none() {
            assert_eq!(releases_url(), RELEASES);
            assert_eq!(asset_prefix(), ASSETS);
        }
        assert!(loopback("http://127.0.0.1:47613"));
        for u in ["http://127.0.0.1:1@evil.example", "http://127.0.0.1:47613@evil.example:80", "https://127.0.0.1:47613", "http://127.0.0.1", "http://127.0.0.1:47613/x", "http://localhost:47613"] {
            assert!(!loopback(u), "{u}");
        }
    }

    #[test]
    fn version_comes_from_version_ts() {
        assert!(semver::Version::parse(version()).is_ok(), "{}", version());
    }

    #[test]
    fn newest_app_release_wins() {
        let release = |prefix: &str, version: &str, edition: &str| serde_json::json!({
            "tag_name": format!("{prefix}{version}"),
            "assets": [{"name": format!("repak-xtra-{edition}-v{version}-windows.zip"), "browser_download_url": "https://example.com/app.zip"}]
        });
        let mut draft = release(crate::xtra_edition::TAG_PREFIX, "0.10.0", crate::xtra_edition::NAME);
        draft["draft"] = true.into();
        let list = vec![
            release(crate::xtra_edition::TAG_PREFIX, "0.2.0", crate::xtra_edition::NAME),
            release(crate::xtra_edition::TAG_PREFIX, "0.3.1", crate::xtra_edition::NAME),
            draft,
            release("other-channel-v", "99.0.0", "other"),
            release(crate::xtra_edition::TAG_PREFIX, "88.0.0", "wrong-edition"),
            serde_json::json!({"tag_name": format!("{}77.0.0", crate::xtra_edition::TAG_PREFIX)}),
        ];
        assert_eq!(newest(&list).unwrap().0.to_string(), "0.3.1");
        assert!(newest(&[]).is_none());
    }

    #[test]
    fn wrong_edition_zip_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        for edition in ["wrong", ""] {
            let path = dir.path().join("update.zip");
            let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            w.start_file("repakxtra.exe", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"app").unwrap();
            if !edition.is_empty() {
                w.start_file("edition.json", zip::write::SimpleFileOptions::default()).unwrap();
                write!(w, "{{\"edition\":\"{edition}\"}}").unwrap();
            }
            w.finish().unwrap();
            assert!(check_update_zip(&path).unwrap_err().contains("edition"));
        }
    }
}
