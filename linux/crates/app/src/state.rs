//! What the window shows, as plain data: the service's notices go in, the UI draws what comes out. Pure, so the
//! window's behaviour is tested without a display.

use crate::service::Notice;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub plat: String,
    pub connected: bool,
    /// It shares its screen (`mirror_source`): this computer can show it.
    pub can_show: bool,
    /// It takes files (`xfer`).
    pub can_send: bool,
    /// Its battery, when it sends one (§14): percent, charging.
    pub battery: Option<(u8, bool)>,
    /// Bluetooth accessories reported in its latest `dev_battery` message (§14).
    pub accessories: Vec<features::notif::BatteryAccessory>,
    /// Clipboard sync disabled for this device.
    pub clipboard_off: bool,
    /// Locked phone that can be unlocked with this computer's fingerprint (§16).
    pub can_unlock: bool,
}

/// A device asking to pair by numeric comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub conn: u64,
    pub name: String,
    pub plat: String,
    pub digits: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AppState {
    pub name: String,
    pub port: u16,
    pub link: String,
    pub devices: Vec<Device>,
    pub prompts: Vec<Prompt>,
    /// The device controlling this computer right now.
    pub controlled_by: Option<String>,
    /// The device this computer's mouse and keyboard are controlling right now.
    pub controlling: Option<String>,
    /// Wayland InputCapture failure reason, if any (shown on Displays with a Retry button).
    pub edge_status: Option<String>,
    /// The phones' notifications, in order.
    pub notifs: Vec<crate::notif::Item>,
    /// The phone's call now.
    pub call: Option<crate::notif::CallItem>,
    /// Every device's screen time (this computer's under the id "").
    pub screen_time: features::screentime::Board,
    /// Why Connect by address didn't work (shown under the field).
    pub connect_error: String,
    /// AirWeb, while it runs.
    pub airweb: Option<crate::airweb::View>,
    /// The Pro mirroring setup in the panel.
    #[cfg(target_os = "linux")]
    pub pro_setup: Option<crate::promirror::SetupView>,
    /// File transfers, newest first (the last few).
    pub transfers: Vec<crate::xfer::Transfer>,
    /// When each finished transfer finished (Settings › Tidy up hides it 5 s later).
    pub finished: std::collections::HashMap<String, std::time::Instant>,
}

impl AppState {
    pub fn apply(&mut self, n: &Notice) {
        match n {
            Notice::MirrorOffer { .. } => {} // opens a window (ui), changes nothing here
            Notice::Started { name, port, link, paired } => {
                self.name = name.clone();
                self.port = *port;
                self.link = link.clone();
                self.devices = paired
                    .iter()
                    .map(|(id, name, plat, clipboard_off)| Device {
                        id: id.clone(),
                        name: name.clone(),
                        plat: plat.clone(),
                        connected: false,
                        can_show: false,
                        can_send: false,
                        battery: None,
                        accessories: Vec::new(),
                        clipboard_off: *clipboard_off,
                        can_unlock: false,
                    })
                    .collect();
            }
            Notice::Prompt { conn, name, plat, digits } => {
                self.prompts.push(Prompt { conn: *conn, name: name.clone(), plat: plat.clone(), digits: digits.clone() });
            }
            Notice::PromptDone { conn } => self.prompts.retain(|p| p.conn != *conn),
            Notice::Ready { id, name, plat, caps, clipboard_off } => {
                let can_show = caps.iter().any(|c| c == protocol::consts::caps::MIRROR_SOURCE);
                let can_send = caps.iter().any(|c| c == protocol::consts::caps::XFER);
                match self.devices.iter_mut().find(|d| d.id == *id) {
                    Some(d) => {
                        d.connected = true;
                        d.name = name.clone();
                        d.plat = plat.clone();
                        d.can_show = can_show;
                        d.can_send = can_send;
                        d.clipboard_off = *clipboard_off;
                    }
                    None => self.devices.push(Device {
                        id: id.clone(),
                        name: name.clone(),
                        plat: plat.clone(),
                        connected: true,
                        can_show,
                        can_send,
                        battery: None,
                        accessories: Vec::new(),
                        clipboard_off: *clipboard_off,
                        can_unlock: false,
                    }),
                }
            }
            Notice::Closed { id, unpaired } => {
                if *unpaired {
                    self.devices.retain(|d| d.id != *id);
                } else if let Some(d) = self.devices.iter_mut().find(|d| d.id == *id) {
                    d.connected = false;
                    d.battery = None;
                    d.accessories.clear();
                    d.can_unlock = false;
                }
            }
            Notice::ClipboardOff { id, off } => {
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == *id) {
                    d.clipboard_off = *off;
                }
            }
            Notice::UnlockState { id, can_unlock } => {
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == *id) {
                    d.can_unlock = *can_unlock;
                }
            }
            Notice::Forgotten { id } => self.devices.retain(|d| d.id != *id),
            Notice::Controlled { by } => self.controlled_by = by.clone(),
            Notice::Controlling { to } => self.controlling = to.clone(),
            Notice::EdgeStatus(msg) => self.edge_status = msg.clone(),
            Notice::Notifs(n) => self.notifs = n.clone(),
            Notice::Call(c) => self.call = c.clone(),
            Notice::Renamed { name } => self.name = name.clone(),
            Notice::ScreenTime(b) => self.screen_time = b.clone(),
            Notice::ConnectFailed { text } => self.connect_error = text.clone(),
            Notice::AirWeb(v) => self.airweb = v.clone(),
            #[cfg(target_os = "linux")]
            Notice::ProSetup(v) => self.pro_setup = v.clone(),
            Notice::PeerRenamed { id, name } => {
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == *id) {
                    d.name = name.clone();
                }
            }
            Notice::Battery { id, level, accessories } => {
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == *id) {
                    d.battery = *level;
                    d.accessories = accessories.clone();
                }
            }
            Notice::Transfer(t) => {
                if t.state == crate::xfer::State::Done {
                    self.finished.entry(t.key.clone()).or_insert_with(std::time::Instant::now);
                }
                match self.transfers.iter_mut().find(|x| x.key == t.key) {
                    Some(x) => *x = t.clone(),
                    None => self.transfers.insert(0, t.clone()),
                }
                self.transfers.truncate(6);
            }
        }
        // Connected first, then by name.
        self.devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    }

    /// The prompt to show now (oldest first).
    pub fn prompt(&self) -> Option<&Prompt> {
        self.prompts.first()
    }

    /// "Ready · 2 connected" style line under the name.
    pub fn status(&self) -> String {
        if let Some(by) = &self.controlled_by {
            return tr!("Controlled by {0}", by);
        }
        if let Some(to) = &self.controlling {
            return tr!("Controlling {0}", to);
        }
        match self.devices.iter().filter(|d| d.connected).count() {
            0 if self.devices.is_empty() => tr!("Ready to pair").into(),
            0 => tr!("No device connected").into(),
            1 => tr!("1 device connected"),
            n => tr!("{0} devices connected", n),
        }
    }
}

/// How a platform is named in the window.
pub fn plat_label(plat: &str) -> &'static str {
    match plat {
        "android" => "Android",
        "macos" => "Mac",
        "windows" => "Windows",
        "linux" => "Linux",
        "ios" => "iPhone",
        _ => "Device",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started() -> AppState {
        let mut s = AppState::default();
        s.apply(&Notice::Started {
            name: "laptop".into(),
            port: 47632,
            link: "airbridge://pair?v=2".into(),
            paired: vec![("m".into(), "Mac".into(), "macos".into(), false), ("p".into(), "Pixel".into(), "android".into(), false)],
        });
        s
    }

    #[test]
    fn paired_devices_start_offline() {
        let s = started();
        assert_eq!(s.devices.len(), 2);
        assert!(s.devices.iter().all(|d| !d.connected));
        assert_eq!(s.status(), "No device connected");
    }

    #[test]
    fn connected_devices_come_first() {
        let mut s = started();
        s.apply(&Notice::Ready { id: "p".into(), name: "Pixel 9".into(), plat: "android".into(), caps: vec!["mirror_source".into()], clipboard_off: false });
        assert_eq!(s.devices[0].name, "Pixel 9");
        assert!(s.devices[0].connected);
        assert_eq!(s.status(), "1 device connected");
        s.apply(&Notice::Ready { id: "new".into(), name: "Desk PC".into(), plat: "windows".into(), caps: vec![], clipboard_off: true });
        assert_eq!(s.devices.len(), 3, "a new pairing is added");
        assert!(s.devices.iter().find(|d| d.id == "new").unwrap().clipboard_off);
        assert_eq!(s.status(), "2 devices connected");
        s.apply(&Notice::Closed { id: "p".into(), unpaired: false });
        assert!(!s.devices.iter().find(|d| d.id == "p").unwrap().connected);
        s.apply(&Notice::Closed { id: "new".into(), unpaired: true });
        assert!(s.devices.iter().all(|d| d.id != "new"), "unpaired by the other side: gone");
        s.apply(&Notice::Forgotten { id: "m".into() });
        assert_eq!(s.devices.len(), 1);
    }

    #[test]
    fn prompts_queue_up() {
        let mut s = started();
        s.apply(&Notice::Prompt { conn: 1, name: "Pixel".into(), plat: "android".into(), digits: "123456".into() });
        s.apply(&Notice::Prompt { conn: 2, name: "Mac".into(), plat: "macos".into(), digits: "654321".into() });
        assert_eq!(s.prompt().unwrap().conn, 1);
        s.apply(&Notice::PromptDone { conn: 1 });
        assert_eq!(s.prompt().unwrap().digits, "654321");
        s.apply(&Notice::PromptDone { conn: 2 });
        assert!(s.prompt().is_none());
    }

    #[test]
    fn labels() {
        assert_eq!(plat_label("macos"), "Mac");
        assert_eq!(plat_label("something"), "Device");
        assert_eq!(AppState::default().status(), "Ready to pair");
        let mut s = AppState::default();
        s.apply(&Notice::Controlled { by: Some("Mac".into()) });
        assert_eq!(s.status(), "Controlled by Mac");
        s.apply(&Notice::Controlled { by: None });
        assert_eq!(s.status(), "Ready to pair");
    }

    #[test]
    fn battery_accessories_cleared_on_disconnect_and_forget() {
        let mut s = started();
        s.apply(&Notice::Ready { id: "p".into(), name: "Pixel".into(), plat: "android".into(), caps: vec![], clipboard_off: false });
        let acc = vec![features::notif::BatteryAccessory {
            id: "bt-1".into(),
            name: "Sony WH-1000XM5".into(),
            kind: "headphones".into(),
            pct: 80,
            charging: false,
        }];
        s.apply(&Notice::Battery { id: "p".into(), level: Some((85, true)), accessories: acc.clone() });
        let p = s.devices.iter().find(|d| d.id == "p").unwrap();
        assert_eq!(p.battery, Some((85, true)));
        assert_eq!(p.accessories, acc);

        s.apply(&Notice::Closed { id: "p".into(), unpaired: false });
        let p = s.devices.iter().find(|d| d.id == "p").unwrap();
        assert_eq!(p.battery, None);
        assert!(p.accessories.is_empty());

        s.apply(&Notice::Ready { id: "m".into(), name: "Mac".into(), plat: "macos".into(), caps: vec![], clipboard_off: false });
        s.apply(&Notice::Battery { id: "m".into(), level: Some((60, false)), accessories: acc });
        s.apply(&Notice::Forgotten { id: "m".into() });
        assert!(s.devices.iter().all(|d| d.id != "m"));
    }
}
