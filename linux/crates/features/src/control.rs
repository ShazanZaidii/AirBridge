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
    /// Wait this long before the next input (lets the desktop see the pointer arrive before a press, and a press
    /// last as long as a real one).
    Pause { ms: u64 },
}

/// After moving the pointer, before pressing: toolkits only take a press on a widget the pointer has entered.
pub const SETTLE_MS: u64 = 12;
/// How long a click's button stays down, like a real mouse click.
pub const PRESS_MS: u64 = 25;
/// A second click this soon and this close to the first lands exactly on the first (desktops only count a
/// double-click within a few pixels; a finger's second tap is never that precise).
pub const DOUBLE_MS: u64 = 600;
pub const DOUBLE_PX: f64 = 120.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Inject(Input),
    Send { peer: String, msg: Value },
    /// A §8.5 action by name: what it means depends on the desktop (`platform::desktop`).
    Action(String),
    /// The status line changed: `Some(name)` = being controlled by that device.
    Status(Option<String>),
    /// §8.8: the files the controller is dragging across, shown by the cursor (`None` = gone).
    Ghost(Option<Ghost>),
    /// §8.8: they were dropped here; they arrive as a transfer from `from`.
    Dropped { what: String, from: String },
}

/// What a carried drag shows by the cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct Ghost {
    /// "IMG_0001.jpg" or "3 items".
    pub label: String,
    /// image, video, audio, folder or file (of the first one).
    pub kind: String,
    pub count: u64,
}

impl Ghost {
    pub fn parse(m: &Value) -> Ghost {
        let names: Vec<&str> = m.get("names").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        let count = m.u("count").unwrap_or(names.len() as u64).max(1);
        let label = match (count, names.first()) {
            (1, Some(n)) => n.to_string(),
            (1, None) => "1 item".into(),
            (n, _) => format!("{n} items"),
        };
        let kind = m.get("kinds").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|k| k.as_str()).unwrap_or("file").to_string();
        Ghost { label, kind, count }
    }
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
    /// Where and when the last click happened (for double-clicks).
    last_click: Option<((f64, f64), u64)>,
    /// A carried drag's ghost is showing (§8.8).
    ghost: Option<Ghost>,
    /// The pointer was last placed by a touch on the picture (`ptr_abs`), so `pos` is exactly where it is. Relative
    /// motion (a trackpad) goes through the desktop's acceleration, so after it `pos` is only an estimate.
    placed: bool,
}

impl Target {
    pub fn new(screen: Option<(f64, f64)>) -> Target {
        Target { screen, lease: None, pos: (0.0, 0.0), keys: vec![], buttons: vec![], busy_told: vec![], last_click: None, ghost: None, placed: false }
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
        if self.ghost.take().is_some() {
            out.push(Do::Ghost(None));
        }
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
                    if self.ghost.take().is_some() {
                        out.push(Do::Ghost(None));
                    }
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
            // §8.8: only from the device that crossed in through an edge.
            "drag_carry" | "drag_drop" | "drag_cancel" if self.lease.as_ref().is_some_and(|l| l.peer == peer && l.edge.is_some()) => {
                if let Some(l) = self.lease.as_mut() {
                    l.last_input = now;
                }
                match t {
                    "drag_carry" => {
                        let g = Ghost::parse(m);
                        self.ghost = Some(g.clone());
                        vec![Do::Ghost(Some(g))]
                    }
                    "drag_drop" => match self.ghost.take() {
                        Some(g) => vec![Do::Ghost(None), Do::Dropped { what: g.label, from: name.to_string() }],
                        None => vec![],
                    },
                    _ => self.ghost.take().map(|_| vec![Do::Ghost(None)]).unwrap_or_default(),
                }
            }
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
                out.extend(self.input(peer, t, m, now));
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

    fn input(&mut self, peer: &str, t: &str, m: &Value, now: u64) -> Vec<Do> {
        let f = |k: &str| m.get(k).and_then(|v| v.as_f64());
        match t {
            "ptr_move" => {
                let (dx, dy) = (f("dx").unwrap_or(0.0), f("dy").unwrap_or(0.0));
                self.placed = false;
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
                    self.placed = true;
                    vec![Do::Inject(Input::Warp { x: self.pos.0, y: self.pos.1 })]
                }
                _ => vec![],
            },
            "ptr_scroll" => vec![Do::Inject(Input::Scroll { dx: f("dx").unwrap_or(0.0), dy: f("dy").unwrap_or(0.0), px: m.b("px").unwrap_or(false) })],
            "ptr_btn" => {
                let (Some(code), Some(down)) = (m.u("b").and_then(keys::button), m.b("down")) else { return vec![] };
                let mut out = Vec::new();
                if down {
                    if !self.buttons.contains(&code) {
                        self.buttons.push(code);
                    }
                    out.push(Do::Inject(Input::Pause { ms: SETTLE_MS }));
                } else {
                    self.buttons.retain(|c| *c != code);
                }
                out.push(Do::Inject(Input::Button { code, down }));
                out
            }
            "ptr_click" => {
                let Some(code) = keys::button(m.u("b").unwrap_or(0)) else { return vec![] };
                let mut out = Vec::new();
                // The second tap of a double on the picture lands where the first did. Only for touches on the picture:
                // a trackpad double-tap doesn't move the pointer, and after relative motion `pos` isn't exact.
                if !self.placed {
                    self.last_click = None;
                } else if m.u("n").unwrap_or(1) >= 2 {
                    if let Some((at, when)) = self.last_click {
                        let near = ((at.0 - self.pos.0).powi(2) + (at.1 - self.pos.1).powi(2)).sqrt() <= DOUBLE_PX;
                        if near && now.saturating_sub(when) <= DOUBLE_MS && self.screen.is_some() {
                            self.pos = at;
                            out.push(Do::Inject(Input::Warp { x: at.0, y: at.1 }));
                        }
                    }
                }
                if self.placed {
                    self.last_click = Some((self.pos, now));
                }
                out.extend([
                    Do::Inject(Input::Pause { ms: SETTLE_MS }),
                    Do::Inject(Input::Button { code, down: true }),
                    Do::Inject(Input::Pause { ms: PRESS_MS }),
                    Do::Inject(Input::Button { code, down: false }),
                ]);
                out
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
            "action" => m.s("name").map(|n| vec![Do::Action(n.to_string())]).unwrap_or_default(),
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
        let d = t.on_message("mac", "Mac", &json!({"t":"ptr_btn","b":0,"down":true}), 2);
        assert_eq!(injects(&d), vec![Input::Pause { ms: SETTLE_MS }, Input::Button { code: keys::BTN_LEFT, down: true }], "a press waits for the pointer to arrive");
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_leave"}), 3);
        assert_eq!(injects(&d), vec![Input::Key { code: 42, down: false }, Input::Button { code: keys::BTN_LEFT, down: false }]);
        assert!(d.contains(&Do::Status(None)));
    }

    #[test]
    fn a_double_tap_lands_on_the_first_spot() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.5,"y":0.5}), 0);
        t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":1}), 0);
        t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.52,"y":0.51}), 200); // the finger lands ~40 px off
        let d = t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":2}), 210);
        assert_eq!(injects(&d)[0], Input::Warp { x: 959.5, y: 539.5 }, "back to the first click");
        // Far away or late: a new click where it is.
        t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.9,"y":0.9}), 300);
        let d = t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":2}), 310);
        assert!(!injects(&d).iter().any(|i| matches!(i, Input::Warp { .. })));
    }

    #[test]
    fn a_trackpad_double_tap_stays_where_the_pointer_is() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        // The pointer was never placed by a touch (pos is 0,0): a double tap must not jump to the corner.
        t.on_message("p", "P", &json!({"t":"ptr_move","dx":500,"dy":400}), 0);
        t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":1}), 10);
        let d = t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":2}), 200);
        assert!(!injects(&d).iter().any(|i| matches!(i, Input::Warp { .. })), "no jump");
        // A touch on the picture, then the trackpad moves on: the next double doesn't go back to the touch.
        t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.5,"y":0.5}), 300);
        t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":1}), 300);
        t.on_message("p", "P", &json!({"t":"ptr_move","dx":30,"dy":0}), 350);
        let d = t.on_message("p", "P", &json!({"t":"ptr_click","b":0,"n":2}), 400);
        assert!(!injects(&d).iter().any(|i| matches!(i, Input::Warp { .. })), "no jump back");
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
        assert_eq!(
            injects(&d),
            vec![
                Input::Pause { ms: SETTLE_MS },
                Input::Button { code: keys::BTN_RIGHT, down: true },
                Input::Pause { ms: PRESS_MS },
                Input::Button { code: keys::BTN_RIGHT, down: false }
            ]
        );
        let d = t.on_message("p", "P", &json!({"t":"ptr_scroll","dx":0,"dy":-12,"px":true}), 1);
        assert_eq!(injects(&d), vec![Input::Scroll { dx: 0.0, dy: -12.0, px: true }]);
        let d = t.on_message("p", "P", &json!({"t":"ptr_abs","x":0.5,"y":1.0}), 2);
        assert_eq!(injects(&d), vec![Input::Warp { x: 499.5, y: 799.0 }]);
        let d = t.on_message("p", "P", &json!({"t":"action","name":"copy"}), 3);
        assert!(d.contains(&Do::Action("copy".into())), "the desktop decides what an action means");
        t.on_message("p", "P", &json!({"t":"key","hid":4,"down":true}), 5);
        let d = t.peer_gone("p");
        assert_eq!(injects(&d), vec![Input::Key { code: 30, down: false }]);
    }

    #[test]
    fn a_carried_drag_shows_a_ghost_and_drops() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.5}), 0);
        let d = t.on_message("mac", "Mac", &json!({"t":"drag_carry","id":3,"names":["IMG_0001.jpg","notes.txt"],"kinds":["image","file"],"count":2}), 10);
        assert_eq!(d, vec![Do::Ghost(Some(Ghost { label: "2 items".into(), kind: "image".into(), count: 2 }))]);
        assert!(t.on_message("pc", "PC", &json!({"t":"drag_drop","id":3}), 20).is_empty(), "only the device that crossed in");
        let d = t.on_message("mac", "Mac", &json!({"t":"drag_drop","id":3}), 30);
        assert_eq!(d, vec![Do::Ghost(None), Do::Dropped { what: "2 items".into(), from: "Mac".into() }]);
        t.on_message("mac", "Mac", &json!({"t":"drag_carry","id":4,"names":["a.pdf"],"kinds":["file"],"count":1}), 40);
        assert!(t.on_message("mac", "Mac", &json!({"t":"ctl_leave"}), 50).contains(&Do::Ghost(None)), "leaving hides it");
        // A trackpad (no edge) can't carry.
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("phone", "Phone", &json!({"t":"ptr_move","dx":1,"dy":1}), 0);
        assert!(t.on_message("phone", "Phone", &json!({"t":"drag_carry","id":1,"names":["x"],"count":1}), 10).is_empty());
    }
}
