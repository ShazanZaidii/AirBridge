//! The app's own settings, in `~/.config/airbridge/settings.json` next to the device store.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    /// The first-run guide was shown (finished or skipped).
    #[serde(default)]
    pub setup_shown: bool,
    /// The user opened the firewall from the guide.
    #[serde(default)]
    pub firewall_opened: bool,
    /// Full screen on another computer's screen takes the whole keyboard.
    #[serde(default = "yes")]
    pub capture_keyboard: bool,
    /// Shortcuts keep this computer's meaning there (Ctrl+C is ⌘C on a Mac); off: keys as printed.
    #[serde(default = "yes")]
    pub home_shortcuts: bool,
    /// Which device sits on which edge of this screen (`features::edge::Layout` as JSON).
    #[serde(default)]
    pub layout: serde_json::Value,
    /// How far to push through an edge to cross: 60 easy, 100 normal, 160 firm.
    #[serde(default = "normal")]
    pub push: u32,
}

fn normal() -> u32 {
    100
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { setup_shown: false, firewall_opened: false, capture_keyboard: true, home_shortcuts: true, layout: serde_json::Value::Null, push: normal() }
    }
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
        assert!(load(d.path()).capture_keyboard && load(d.path()).home_shortcuts, "keyboard choices default to on");
        save(d.path(), &Settings { setup_shown: true, ..Settings::default() });
        assert!(load(d.path()).setup_shown);
        std::fs::write(path(d.path()), b"{not json").unwrap();
        assert_eq!(load(d.path()), Settings::default(), "a broken file means defaults");
    }
}
