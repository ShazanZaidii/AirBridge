//! Being controlled (protocol.md §8.1–§8.6, this computer as `ctl_target`): who holds the control lease, where the
//! cursor entered and when it leaves again, what is held down, and which input to inject. Pure: the app feeds in
//! messages and the clock, and carries out the [`Do`]s (inject through the platform's injector, send to a peer).

use crate::keys;
use protocol::message::{msg, Read};
use serde_json::Value;

/// Input to inject, in Linux terms (evdev codes, pixels).
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Relative motion in pixels.
    Move { dx: f64, dy: f64 },
    /// Absolute position in pixels on the whole screen.
    Warp { x: f64, y: f64 },
    Button { code: u16, down: bool },
    /// Content motion: + dy = content up (wheel down). `px` = trackpad pixels, else notches.
    Scroll { dx: f64, dy: f64, px: bool },
    Key { code: u16, down: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Inject(Input),
    Send { peer: String, msg: Value },
    /// The status line changed: `Some(name)` = being controlled by that device.
    Status(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub fn parse(s: &str) -> Option<Edge> {
        Some(match s {
            "left" => Edge::Left,
            "right" => Edge::Right,
            "top" => Edge::Top,
            "bottom" => Edge::Bottom,
            _ => return None,
        })
    }
    pub fn wire(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Right => "right",
            Edge::Top => "top",
            Edge::Bottom => "bottom",
        }
    }
}

struct Lease {
    peer: String,
    name: String,
    /// The edge the cursor came in through (`ctl_enter`); `None` = implicit (trackpad / mirror input).
    edge: Option<Edge>,
    last_input: u64,
}

/// An implicit lease ends after this much quiet (§8.6), or this much with a button down.
pub const IMPLICIT_MS: u64 = 1500;
pub const BUTTON_WATCHDOG_MS: u64 = 5000;
/// Safety net: no message from the holder for this long releases everything.
pub const SILENT_MS: u64 = 10_000;
/// How far past the entry edge the cursor must be pushed to go back (pixels).
pub const LEAVE_PX: f64 = 2.0;

pub struct Target {
    /// The screen in pixels (all displays' bounding box); `None` when unknown (then edges can't be tracked).
    screen: Option<(f64, f64)>,
    lease: Option<Lease>,
    /// Where the cursor is, as far as we moved it (pixels).
    pos: (f64, f64),
    keys: Vec<u16>,
    buttons: Vec<u16>,
    busy_told: Vec<(String, u64)>,
}

impl Target {
    pub fn new(screen: Option<(f64, f64)>) -> Target {
        Target { screen, lease: None, pos: (0.0, 0.0), keys: vec![], buttons: vec![], busy_told: vec![] }
    }

    pub fn holder(&self) -> Option<&str> {
        self.lease.as_ref().map(|l| l.peer.as_str())
    }

    fn release_all(&mut self) -> Vec<Do> {
        let mut out: Vec<Do> = self.keys.drain(..).map(|code| Do::Inject(Input::Key { code, down: false })).collect();
        out.extend(self.buttons.drain(..).map(|code| Do::Inject(Input::Button { code, down: false })));
        out
    }

    fn end_lease(&mut self) -> Vec<Do> {
        let mut out = self.release_all();
        if self.lease.take().is_some() {
            out.push(Do::Status(None));
        }
        out
    }

    fn entry_point(&self, edge: Edge, rel: f64) -> (f64, f64) {
        let (w, h) = self.screen.unwrap_or((0.0, 0.0));
        let rel = rel.clamp(0.0, 1.0);
        match edge {
            Edge::Left => (0.0, rel * (h - 1.0)),
            Edge::Right => (w - 1.0, rel * (h - 1.0)),
            Edge::Top => (rel * (w - 1.0), 0.0),
            Edge::Bottom => (rel * (w - 1.0), h - 1.0),
        }
    }

    /// One message from `peer` (shown as `name` in "Controlled by …").
    pub fn on_message(&mut self, peer: &str, name: &str, m: &Value, now: u64) -> Vec<Do> {
        let Some(t) = m.t() else { return vec![] };
        match t {
            "ctl_enter" => {
                let mut out = Vec::new();
                if let Some(old) = self.lease.as_ref().filter(|l| l.peer != peer) {
                    // §8.6: a person pushing a cursor always wins; the old holder hears why.
                    let leave = match old.edge {
                        Some(e) => msg("ctl_leave").str("edge", e.wire()).num("rel", serde_json::Number::from_f64(0.5).unwrap()).build(),
                        None => msg("ctl_busy").str("holder", name).build(),
                    };
                    out.push(Do::Send { peer: old.peer.clone(), msg: leave });
                    out.extend(self.release_all());
                }
                let edge = m.s("edge").and_then(Edge::parse);
                let rel = m.get("rel").and_then(|v| v.as_f64()).unwrap_or(0.5);
                self.lease = Some(Lease { peer: peer.into(), name: name.into(), edge, last_input: now });
                if let (Some(e), Some(_)) = (edge, self.screen) {
                    self.pos = self.entry_point(e, rel);
                    out.push(Do::Inject(Input::Warp { x: self.pos.0, y: self.pos.1 }));
                }
                out.push(Do::Send { peer: peer.into(), msg: msg("ctl_ack").build() });
                out.push(Do::Status(Some(name.into())));
                out
            }
            "ctl_leave" if self.holder() == Some(peer) => self.end_lease(),
            "ptr_move" | "ptr_abs" | "ptr_scroll" | "ptr_btn" | "ptr_click" | "key" | "action" => {
                let mut out = Vec::new();
                match self.lease.as_mut() {
                    Some(l) if l.peer == peer => l.last_input = now,
                    Some(l) => {
                        let holder = l.name.clone();
                        if self.should_tell_busy(peer, now) {
                            return vec![Do::Send { peer: peer.into(), msg: msg("ctl_busy").str("holder", holder).build() }];
                        }
                        return vec![];
                    }
                    None => {
                        self.lease = Some(Lease { peer: peer.into(), name: name.into(), edge: None, last_input: now });
                        out.push(Do::Status(Some(name.into())));
                    }
                }
                out.extend(self.input(peer, t, m));
                out
            }
            _ => vec![],
        }
    }

    fn should_tell_busy(&mut self, peer: &str, now: u64) -> bool {
        self.busy_told.retain(|(_, at)| now.saturating_sub(*at) < 2000);
        if self.busy_told.iter().any(|(p, _)| p == peer) {
            return false;
        }
        self.busy_told.push((peer.into(), now));
        true
    }

    fn input(&mut self, peer: &str, t: &str, m: &Value) -> Vec<Do> {
        let f = |k: &str| m.get(k).and_then(|v| v.as_f64());
        match t {
            "ptr_move" => {
                let (dx, dy) = (f("dx").unwrap_or(0.0), f("dy").unwrap_or(0.0));
                let mut out = vec![Do::Inject(Input::Move { dx, dy })];
                if let (Some((w, h)), Some(edge)) = (self.screen, self.lease.as_ref().and_then(|l| l.edge)) {
                    let (nx, ny) = (self.pos.0 + dx, self.pos.1 + dy);
                    let past = match edge {
                        Edge::Left => nx < -LEAVE_PX,
                        Edge::Right => nx > w - 1.0 + LEAVE_PX,
                        Edge::Top => ny < -LEAVE_PX,
                        Edge::Bottom => ny > h - 1.0 + LEAVE_PX,
                    };
                    self.pos = (nx.clamp(0.0, w - 1.0), ny.clamp(0.0, h - 1.0));
                    if past {
                        // §8.1: pushed back out through the entry edge: hand the cursor back.
                        let rel = match edge {
                            Edge::Left | Edge::Right => self.pos.1 / (h - 1.0).max(1.0),
                            _ => self.pos.0 / (w - 1.0).max(1.0),
                        };
                        let leave = msg("ctl_leave").str("edge", edge.wire()).value("rel", Value::from(rel)).build();
                        out.push(Do::Send { peer: peer.into(), msg: leave });
                        out.extend(self.end_lease());
                    }
                }
                out
            }
            "ptr_abs" => match (self.screen, f("x"), f("y")) {
                (Some((w, h)), Some(x), Some(y)) => {
                    self.pos = (x.clamp(0.0, 1.0) * (w - 1.0), y.clamp(0.0, 1.0) * (h - 1.0));
                    vec![Do::Inject(Input::Warp { x: self.pos.0, y: self.pos.1 })]
                }
                _ => vec![],
            },
            "ptr_scroll" => vec![Do::Inject(Input::Scroll { dx: f("dx").unwrap_or(0.0), dy: f("dy").unwrap_or(0.0), px: m.b("px").unwrap_or(false) })],
            "ptr_btn" => {
                let (Some(code), Some(down)) = (m.u("b").and_then(keys::button), m.b("down")) else { return vec![] };
                if down {
                    if !self.buttons.contains(&code) {
                        self.buttons.push(code);
                    }
                } else {
                    self.buttons.retain(|c| *c != code);
                }
                vec![Do::Inject(Input::Button { code, down })]
            }
            "ptr_click" => {
                let Some(code) = keys::button(m.u("b").unwrap_or(0)) else { return vec![] };
                vec![Do::Inject(Input::Button { code, down: true }), Do::Inject(Input::Button { code, down: false })]
            }
            "key" => {
                let (Some(code), Some(down)) = (m.u("hid").and_then(|h| keys::hid_to_evdev(h as u32)), m.b("down")) else { return vec![] };
                if down {
                    if !self.keys.contains(&code) {
                        self.keys.push(code);
                    }
                } else {
                    self.keys.retain(|c| *c != code);
                }
                vec![Do::Inject(Input::Key { code, down })]
            }
            "action" => action(m.s("name").unwrap_or("")),
            _ => vec![],
        }
    }

    /// Call about every 100 ms: implicit leases expire, a silent holder is let go.
    pub fn tick(&mut self, now: u64) -> Vec<Do> {
        let Some(l) = &self.lease else { return vec![] };
        let quiet = now.saturating_sub(l.last_input);
        let limit = match l.edge {
            Some(_) => SILENT_MS,
            None if !self.buttons.is_empty() => BUTTON_WATCHDOG_MS,
            None => IMPLICIT_MS,
        };
        if quiet >= limit { self.end_lease() } else { vec![] }
    }

    /// The holder's session ended.
    pub fn peer_gone(&mut self, peer: &str) -> Vec<Do> {
        if self.holder() == Some(peer) { self.end_lease() } else { vec![] }
    }
}

/// §8.5 actions this computer can do, as key presses (desktops differ; these are the common shortcuts).
fn action(name: &str) -> Vec<Do> {
    const SUPER: u16 = 125;
    const CTRL: u16 = 29;
    let chord = |codes: &[u16]| -> Vec<Do> {
        let mut v: Vec<Do> = codes.iter().map(|&c| Do::Inject(Input::Key { code: c, down: true })).collect();
        v.extend(codes.iter().rev().map(|&c| Do::Inject(Input::Key { code: c, down: false })));
        v
    };
    match name {
        "vol_up" => chord(&[115]),
        "vol_down" => chord(&[114]),
        "vol_mute" => chord(&[113]),
        "media_play_pause" => chord(&[164]),
        "media_next" => chord(&[163]),
        "media_prev" => chord(&[165]),
        "brightness_up" => chord(&[225]),
        "brightness_down" => chord(&[224]),
        // The overview / launcher (GNOME Activities, KDE, Xfce's menu) and search are the Super key.
        "mission_control" | "spotlight" => chord(&[SUPER]),
        "app_expose" => chord(&[56, 15]),      // Alt+Tab: switch window
        "app_drawer" => chord(&[SUPER, 30]),   // Super+A: the app grid (GNOME)
        "desktop_left" => chord(&[CTRL, 56, 105]),  // Ctrl+Alt+Left: workspace on the left
        "desktop_right" => chord(&[CTRL, 56, 106]), // Ctrl+Alt+Right
        "notifications" => chord(&[SUPER, 47]), // Super+V: notification list (GNOME)
        "show_desktop" => chord(&[SUPER, 32]), // Super+D
        "lock" => chord(&[SUPER, 38]),         // Super+L
        "copy" => chord(&[CTRL, 46]),
        "paste" => chord(&[CTRL, 47]),
        "zoom_in" => chord(&[CTRL, 13]),
        "zoom_out" => chord(&[CTRL, 12]),
        "screenshot" => chord(&[99]),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn injects(d: &[Do]) -> Vec<Input> {
        d.iter().filter_map(|x| if let Do::Inject(i) = x { Some(i.clone()) } else { None }).collect()
    }
    fn sent(d: &[Do]) -> Vec<(String, Value)> {
        d.iter().filter_map(|x| if let Do::Send { peer, msg } = x { Some((peer.clone(), msg.clone())) } else { None }).collect()
    }

    #[test]
    fn enter_ack_and_warp_to_the_edge() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.5}), 0);
        assert_eq!(injects(&d), vec![Input::Warp { x: 0.0, y: 539.5 }]);
        assert_eq!(sent(&d), vec![("mac".to_string(), json!({"t":"ctl_ack"}))]);
        assert!(d.contains(&Do::Status(Some("Mac".into()))));
        assert_eq!(t.holder(), Some("mac"));
    }

    #[test]
    fn pushing_back_out_hands_the_cursor_back() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.25}), 0);
        t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":100,"dy":0}), 10);
        assert!(sent(&t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":-50,"dy":0}), 20)).is_empty());
        let d = t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":-60,"dy":0}), 30);
        let s = sent(&d);
        assert_eq!(s[0].1["t"], "ctl_leave");
        assert_eq!(s[0].1["edge"], "left");
        assert!((s[0].1["rel"].as_f64().unwrap() - 0.25).abs() < 0.01);
        assert_eq!(t.holder(), None);
    }

    #[test]
    fn held_keys_are_released_on_leave() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"right","rel":0.5}), 0);
        let d = t.on_message("mac", "Mac", &json!({"t":"key","hid":0xE1,"down":true,"mods":1}), 1);
        assert_eq!(injects(&d), vec![Input::Key { code: 42, down: true }]);
        t.on_message("mac", "Mac", &json!({"t":"ptr_btn","b":0,"down":true}), 2);
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_leave"}), 3);
        assert_eq!(injects(&d), vec![Input::Key { code: 42, down: false }, Input::Button { code: keys::BTN_LEFT, down: false }]);
        assert!(d.contains(&Do::Status(None)));
    }

    #[test]
    fn trackpad_takes_an_implicit_lease_that_expires() {
        let mut t = Target::new(None);
        let d = t.on_message("phone", "Pixel", &json!({"t":"ptr_move","dx":3,"dy":4}), 0);
        assert_eq!(injects(&d), vec![Input::Move { dx: 3.0, dy: 4.0 }]);
        assert_eq!(t.holder(), Some("phone"));
        // Another device is told it's busy, once per 2 s.
        assert_eq!(sent(&t.on_message("pc", "PC", &json!({"t":"ptr_move","dx":1,"dy":1}), 100))[0].1, json!({"t":"ctl_busy","holder":"Pixel"}));
        assert!(t.on_message("pc", "PC", &json!({"t":"ptr_move","dx":1,"dy":1}), 200).is_empty());
        assert!(t.tick(1000).is_empty());
        assert!(t.tick(1600).contains(&Do::Status(None)));
        assert_eq!(t.holder(), None);
    }

    #[test]
    fn a_push_wins_over_a_trackpad() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("phone", "Pixel", &json!({"t":"ptr_move","dx":3,"dy":4}), 0);
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"top","rel":0.1}), 10);
        assert_eq!(sent(&d)[0], ("phone".to_string(), json!({"t":"ctl_busy","holder":"Mac"})));
        assert_eq!(t.holder(), Some("mac"));
    }

    #[test]
    fn clicks_scroll_actions_and_gone() {
        let mut t = Target::new(Some((1000.0, 800.0)));
        let d = t.on_message("p", "P", &json!({"t":"ptr_click","b":1,"n":1}), 0);
        assert_eq!(injects(&d), vec![Input::Button { code: keys::BTN_RIGHT, down: true }, Input::Button { code: keys::BTN_RIGHT, down: false }]);
        let d = t.on_message("p", "P", &json!({"t":"ptr_scroll","dx":0,"dy":-12,"px":true}), 1);
        assert_eq!(injects(&d), vec![Input::Scroll { dx: 0.0, dy: -12.0, px: true }]);
        let d = t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.5,"y":1.0}), 2);
        assert_eq!(injects(&d), vec![Input::Warp { x: 499.5, y: 799.0 }]);
        let d = t.on_message("p", "P", &json!({"t":"action","name":"copy"}), 3);
        assert_eq!(injects(&d).len(), 4, "Ctrl+C down and up");
        assert!(t.on_message("p", "P", &json!({"t":"action","name":"unknown_thing"}), 4).iter().all(|d| !matches!(d, Do::Inject(_))));
        t.on_message("p", "P", &json!({"t":"key","hid":4,"down":true}), 5);
        let d = t.peer_gone("p");
        assert_eq!(injects(&d), vec![Input::Key { code: 30, down: false }]);
    }
}
