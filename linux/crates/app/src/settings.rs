//! The app's own settings, in `~/.config/airbridge/settings.json` next to the device store.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    /// Paired devices that said they are a TV (`hello.form` = "tv", protocol §3.1, #52), by id: shown as a TV while offline
    /// too. Their plat stays "android", so nothing else treats them differently.
    #[serde(default)]
    pub tv_peers: Vec<String>,
    /// The first-run guide was shown (finished or skipped).
    #[serde(default)]
    pub setup_shown: bool,
    /// The user opened the firewall from the guide.
    #[serde(default)]
    pub firewall_opened: bool,
    /// A shown screen's resolution ("auto", "1080p", "720p", "480p") and pictures a second (0 = Auto): features::quality.
    #[serde(default = "auto")]
    pub mirror_resolution: String,
    #[serde(default)]
    pub mirror_fps: u32,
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
    /// An iPhone's own notifications and calls, read over Bluetooth (§17.1). The iPhone asks to pair the first time.
    #[serde(default)]
    pub iphone_alerts: bool,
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
    /// Look for a new version at the start.
    #[serde(default = "yes")]
    pub update_check: bool,
    /// The app's language (`words::CHOICES`), "" = the desktop's.
    #[serde(default)]
    pub language: String,
    /// The tips opened by themselves once (or never will: see [`decide_tips`]).
    #[serde(default)]
    pub tips_seen: bool,
    #[serde(default)]
    pub tips_decided: bool,
    /// Alt has to be held to cross an edge.
    #[serde(default)]
    pub alt_cross: bool,
    /// Space in the file manager looks inside the selected file.
    #[serde(default = "yes")]
    pub preview_space: bool,
    /// Automatically forget paired devices that have been inactive for 30 days.
    #[serde(default)]
    pub forget_inactive_30d: bool,
    /// Prompt for fingerprint unlock when the cursor crosses onto a locked phone (§16).
    #[serde(default = "yes")]
    pub unlock_on_cross: bool,
}

/// Once, at the first start of a version that opens the tips by itself: whoever had devices paired before doesn't need them,
/// and an update is no reason to explain it again.
pub fn decide_tips(used_before: bool) {
    let dir = net::store::default_dir();
    let mut s = load(&dir);
    if !s.tips_decided {
        s.tips_decided = true;
        s.tips_seen |= used_before;
        save(&dir, &s);
    }
}

impl Settings {
    /// A switch by its name in settings.json; false for an unknown name.
    pub fn set_flag(&mut self, name: &str, on: bool) -> bool {
        let f = match name {
            "drop_dock" => &mut self.drop_dock,
            "tidy" => &mut self.tidy,
            "phone_notifs" => &mut self.phone_notifs,
            "phone_calls" => &mut self.phone_calls,
            "iphone_alerts" => &mut self.iphone_alerts,
            "share_notifs" => &mut self.share_notifs,
            "desktop_widgets" => &mut self.desktop_widgets,
            "phone_sounds" => &mut self.phone_sounds,
            "phone_battery" => &mut self.phone_battery,
            "track_screen_time" => &mut self.track_screen_time,
            "capture_keyboard" => &mut self.capture_keyboard,
            "home_shortcuts" => &mut self.home_shortcuts,
            "talk_here" => &mut self.talk_here,
            "update_check" => &mut self.update_check,
            "alt_cross" => &mut self.alt_cross,
            "preview_space" => &mut self.preview_space,
            "forget_inactive_30d" => &mut self.forget_inactive_30d,
            "unlock_on_cross" => &mut self.unlock_on_cross,
            _ => return false,
        };
        *f = on;
        true
    }
}

fn normal() -> u32 {
    100
}

fn auto() -> String {
    "auto".into()
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            tv_peers: Vec::new(),
            setup_shown: false,
            firewall_opened: false,
            mirror_resolution: auto(),
            mirror_fps: 0,
            capture_keyboard: true,
            home_shortcuts: true,
            layout: serde_json::Value::Null,
            push: normal(),
            clip_filters: vec![],
            drop_dock: true,
            tidy: true,
            phone_notifs: true,
            phone_calls: true,
            iphone_alerts: false,
            phone_sounds: true,
            phone_battery: true,
            track_screen_time: true,
            share_notifs: true,
            desktop_widgets: false,
            call_ring: 0,
            talk_here: true,
            update_check: true,
            language: String::new(),
            tips_seen: false,
            tips_decided: false,
            alt_cross: false,
            preview_space: true,
            forget_inactive_30d: false,
            unlock_on_cross: true,
        }
    }
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

/// The TV list, read once and kept in step with what is saved.
fn tvs() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static TVS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    TVS.get_or_init(|| std::sync::Mutex::new(load(&net::store::default_dir()).tv_peers.into_iter().collect()))
}

/// A device said (in its hello) whether it is a TV: remember it by id.
pub fn note_form(id: &str, form: Option<&str>) {
    let tv = form == Some("tv");
    let mut set = tvs().lock().unwrap_or_else(|e| e.into_inner());
    if set.contains(id) == tv {
        return;
    }
    if tv { set.insert(id.to_string()); } else { set.remove(id); }
    let dir = net::store::default_dir();
    let mut s = load(&dir);
    s.tv_peers = set.iter().cloned().collect();
    s.tv_peers.sort();
    save(&dir, &s);
}

/// The device with this id said it is a TV.
pub fn is_tv(id: &str) -> bool {
    tvs().lock().unwrap_or_else(|e| e.into_inner()).contains(id)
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
