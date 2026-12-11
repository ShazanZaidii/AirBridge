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
    /// Copied text matching one of these stays here: (0 starts with, 1 contains, 2 ends with, text).
    #[serde(default)]
    pub clip_filters: Vec<(u8, String)>,
    /// Files dropped on AirBridge's window are sent.
    #[serde(default = "yes")]
    pub drop_dock: bool,
    /// Finished transfers leave the list after 5 seconds.
    #[serde(default = "yes")]
    pub tidy: bool,
    #[serde(default = "yes")]
    pub phone_notifs: bool,
    #[serde(default = "yes")]
    pub phone_calls: bool,
    #[serde(default = "yes")]
    pub phone_sounds: bool,
    #[serde(default = "yes")]
    pub phone_battery: bool,
    /// This computer counts its own screen time and shares it.
    #[serde(default = "yes")]
    pub track_screen_time: bool,
    /// The Batteries and Screen Time widgets on the desktop.
    #[serde(default)]
    pub desktop_widgets: bool,
    /// This computer's own notifications show on your other devices (§13 as a source).
    #[serde(default = "yes")]
    pub share_notifs: bool,
    /// Ring on this computer (§13.5): 0 Smart, 1 Always, 2 Never.
    #[serde(default)]
    pub call_ring: u8,
    /// Calls answered here use this computer's speakers and microphone over Bluetooth (§13.4).
    #[serde(default = "yes")]
    pub talk_here: bool,
}

impl Settings {
    /// A switch by its name in settings.json; false for an unknown name.
    pub fn set_flag(&mut self, name: &str, on: bool) -> bool {
        let f = match name {
            "drop_dock" => &mut self.drop_dock,
            "tidy" => &mut self.tidy,
            "phone_notifs" => &mut self.phone_notifs,
            "phone_calls" => &mut self.phone_calls,
            "share_notifs" => &mut self.share_notifs,
            "desktop_widgets" => &mut self.desktop_widgets,
            "phone_sounds" => &mut self.phone_sounds,
            "phone_battery" => &mut self.phone_battery,
            "track_screen_time" => &mut self.track_screen_time,
            "capture_keyboard" => &mut self.capture_keyboard,
            "home_shortcuts" => &mut self.home_shortcuts,
            "talk_here" => &mut self.talk_here,
            _ => return false,
        };
        *f = on;
        true
    }
}

fn normal() -> u32 {
    100
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            setup_shown: false,
            firewall_opened: false,
            capture_keyboard: true,
            home_shortcuts: true,
            layout: serde_json::Value::Null,
            push: normal(),
            clip_filters: vec![],
            drop_dock: true,
            tidy: true,
            phone_notifs: true,
            phone_calls: true,
            phone_sounds: true,
            phone_battery: true,
            track_screen_time: true,
            share_notifs: true,
            desktop_widgets: false,
            call_ring: 0,
            talk_here: true,
        }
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
        let mut s = Settings::default();
        assert!(s.set_flag("phone_calls", false) && !s.phone_calls);
        assert!(!s.set_flag("nope", true));
        std::fs::write(path(d.path()), br#"{"setup_shown":true}"#).unwrap();
        assert!(load(d.path()).phone_notifs && load(d.path()).track_screen_time, "new switches default to on in an old file");
    }
}
