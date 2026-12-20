//! repakxtra: cache the widget paths only. The current character data still supplies names and sort order.
use super::{heroes_from, heroes_listed, sorted_heroes, KoHero, WIDGETS};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Key {
    version: u32,
    build: String,
    chunks: u64,
    mappings: (String, [u8; 32]),
}

fn key(paks: &Path, usmap: &str) -> Option<Key> {
    use crate::{xtra_broken, xtra_iostore_read};
    let containers = xtra_broken::game_containers(paks);
    let stamps = xtra_iostore_read::game_stamps(paks);
    if containers.is_empty() || containers.len() != stamps.len() {
        return None;
    }
    Some(Key {
        version: 1,
        build: xtra_broken::build_key(&containers),
        chunks: xtra_iostore_read::generation_hash(&stamps),
        mappings: (usmap.to_lowercase(), crate::xtra_usmap_diff::content_id(Path::new(usmap))?),
    })
}

#[derive(Serialize, Deserialize)]
struct Saved {
    key: Key,
    widgets: Vec<String>,
    checksum: [u8; 32],
}

impl Saved {
    fn checksum(key: &Key, widgets: &[String]) -> Option<[u8; 32]> {
        Some(Sha256::digest(serde_json::to_vec(&(key, widgets)).ok()?).into())
    }

    fn read(path: &Path, key: &Key) -> Option<Self> {
        if std::fs::metadata(path).ok()?.len() > 1_048_576 { return None; }
        let saved: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        if &saved.key != key || saved.widgets.is_empty() || saved.checksum != Self::checksum(key, &saved.widgets)? {
            return None;
        }
        if saved.widgets.iter().any(|w| !w.get(..WIDGETS.len()).is_some_and(|s| s.eq_ignore_ascii_case(WIDGETS)) || w.contains("..") || w.contains(['\\', ':'])) {
            return None;
        }
        Some(saved)
    }

    fn heroes(&self) -> Option<Vec<KoHero>> {
        let list = heroes_from(self.widgets.iter().cloned());
        (list.len() == self.widgets.len()).then(|| sorted_heroes(list))
    }
}

fn store() -> PathBuf {
    let dir = if cfg!(test) { std::env::temp_dir().join("repakxtra-test-ko") } else { crate::app_dir() };
    dir.join("ko-heroes.json")
}

static LAST: Mutex<Option<Saved>> = Mutex::new(None);

pub(super) fn listed(paks: &Path, usmap: &str) -> Option<Vec<KoHero>> {
    // Share the first walk between simultaneous editor and preview requests.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let Some(now) = key(paks, usmap) else {
        return heroes_listed(paks, crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(paks)));
    };
    let path = store();
    if last.as_ref().is_none_or(|s| s.key != now) {
        *last = Saved::read(&path, &now);
    }
    if let Some(list) = last.as_ref().and_then(Saved::heroes) {
        return Some(list);
    }
    let list = heroes_listed(paks, now.chunks)?;
    if !list.is_empty() && key(paks, usmap).as_ref() == Some(&now) {
        let widgets: Vec<_> = list.iter().map(|h| h.widget.clone()).collect();
        let Some(checksum) = Saved::checksum(&now, &widgets) else { return Some(list) };
        let saved = Saved { checksum, key: now, widgets };
        if let Ok(text) = serde_json::to_string(&saved) {
            if let Some(dir) = path.parent() {
                if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| crate::xtra_datadir::write_atomic(&path, &text)) {
                    log::warn!("Could not save the KO hero list: {e}");
                }
            }
        }
        *last = Some(saved);
    }
    Some(list)
}

#[cfg(test)]
pub(super) fn forget() { *LAST.lock().unwrap() = None; }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_and_the_saved_widgets_must_match() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("list.json");
        let key = Key { version: 1, build: "current".into(), chunks: 10, mappings: ("map".into(), [0; 32]) };
        let widgets = vec![format!("{}1026/WBP_Battle_Kill_1026_V3", WIDGETS.to_ascii_lowercase())];
        let mut saved = Saved { checksum: Saved::checksum(&key, &widgets).unwrap(), key: key.clone(), widgets };
        let write = |s: &Saved| std::fs::write(&path, serde_json::to_vec(s).unwrap()).unwrap();
        assert!(Saved::read(&path, &key).is_none());
        write(&saved);
        assert_eq!(Saved::read(&path, &key).unwrap().heroes().unwrap()[0].id, "1026");
        for other in [
            Key { version: 2, ..key.clone() }, Key { build: "next".into(), ..key.clone() },
            Key { chunks: 11, ..key.clone() }, Key { mappings: ("other".into(), [0; 32]), ..key.clone() },
            Key { mappings: ("map".into(), [1; 32]), ..key.clone() },
        ] {
            assert!(Saved::read(&path, &other).is_none());
        }
        saved.widgets[0].push('1');
        write(&saved);
        assert!(Saved::read(&path, &key).is_none());
        saved.widgets[0] = "../escape".into();
        saved.checksum = Saved::checksum(&key, &saved.widgets).unwrap();
        write(&saved);
        assert!(Saved::read(&path, &key).is_none());
        std::fs::write(&path, "{").unwrap();
        assert!(Saved::read(&path, &key).is_none());
    }
}
