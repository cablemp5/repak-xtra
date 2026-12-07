//! repakxtra: the self-updater checks repakxtra's own releases (cablemp5/repak-xtra), not upstream Repak X's.
//! App releases are published as GitHub's "Latest" now (older ones were pre-releases). The list is still read rather
//! than releases/latest: preview kit releases share the repo, and newest() skips their tags.

const RELEASES: &str = "https://api.github.com/repos/cablemp5/repak-xtra/releases?per_page=30";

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

/// What this copy downloads from the release: its installer for a release copy, when the release has one, else the zip
/// (every release keeps the zip, so copies from before the installer still update).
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

/// A client for downloads: it gives up when GitHub stops answering (15 s to connect, 60 s with no data) instead of hanging
/// with the progress bar frozen. No total limit, so a big file on a slow line still finishes.
pub fn download_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap_or_default()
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

/// The newest release when it is newer than this build, with its app zip (never the preview kit's).
pub async fn check() -> Result<Option<crate::UpdateInfo>, String> {
    crate::ui_log::info("Update", "Checking for a newer repakxtra release...");
    let res = reqwest::Client::new()
        .get(RELEASES)
        .header("User-Agent", "repakxtra")
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("GitHub returned {}", res.status()));
    }
    let list: Vec<serde_json::Value> = res.json().await.map_err(|e| e.to_string())?;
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

/// A downloaded update must be a zip holding the app (an .exe at its root or in one top folder). Anything else would
/// unpack to nothing, and the updater would only restart the old version (v0.5.0 first shipped a tar named .zip).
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

/// Releases since v0.5.0 (and preview kits) publish `<zip>.sha256` ("<hex>  <name>") beside the zip, and the download must
/// match it. A release without one (404) is refused. The checksum comes from the same release as the zip: it catches a
/// corrupted or swapped download, not a release someone else published.
pub async fn verify_checksum(client: &reqwest::Client, asset_url: &str, path: &std::path::Path) -> Result<String, String> {
    let res = client.get(format!("{asset_url}.sha256")).header("User-Agent", "repakxtra").send().await
        .map_err(|e| format!("Could not download the checksum: {e}"))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("This release publishes no checksum, so the download was not used. Nothing was changed.".into());
    }
    if !res.status().is_success() {
        return Err(format!("Could not download the checksum: GitHub returned {}", res.status()));
    }
    let text = res.text().await.map_err(|e| format!("Could not read the checksum: {e}"))?;
    let name = asset_url.rsplit('/').next().unwrap_or_default(); // the published name (a kit is saved under another)
    let expected = parse_sha256(&text, name)?;
    let path = path.to_path_buf();
    let actual = tokio::task::spawn_blocking(move || sha256_file(&path)).await.map_err(|e| e.to_string())??;
    if expected != actual {
        return Err("The download does not match its published checksum. Nothing was changed. Try again.".into());
    }
    crate::ui_log::info("Update", "Download matches the release's checksum");
    Ok(expected)
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).map_err(|e| e.to_string())?, &mut hasher).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// The lowercase digest a .sha256 file gives for `file_name`. Takes a bare digest, sha256sum's "<hex>  name" (or
/// " *name"), "name: <hex>" and BSD's "SHA256 (name) = <hex>", one file per line. A line naming another file is skipped.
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

    mod legacy {
        include!("../tests/fixtures/legacy_update.rs");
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
