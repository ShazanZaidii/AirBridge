//! The app's own settings, in `~/.config/airbridge/settings.json` next to the device store.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    /// The first-run guide was shown (finished or skipped).
    #[serde(default)]
    pub setup_shown: bool,
    /// The user opened the firewall from the guide.
    #[serde(default)]
    pub firewall_opened: bool,
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

pub fn load(dir: &Path) -> Settings {
    std::fs::read(path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(dir: &Path, s: &Settings) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(json) = serde_json::to_vec_pretty(s) {
        let _ = std::fs::write(path(dir), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()), Settings::default());
        save(d.path(), &Settings { setup_shown: true, firewall_opened: false });
        assert!(load(d.path()).setup_shown);
        std::fs::write(path(d.path()), b"{not json").unwrap();
        assert_eq!(load(d.path()), Settings::default(), "a broken file means defaults");
    }
}
