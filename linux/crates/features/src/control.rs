//! Being controlled (protocol.md §8.1–§8.6, this computer as `ctl_target`): who holds the control lease, where the
//! cursor entered and when it leaves again, what is held down, and which input to inject. Pure: the app feeds in
//! messages and the clock, and carries out the [`Do`]s (inject through the platform's injector, send to a peer).

use crate::edge::{EdgePush, Layout, Push};
use crate::keys;
use protocol::message::{msg, Read};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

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
    /// Light this edge while a push against it charges, 0…1 (0 = off).
    Glow(Edge, f64),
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
    /// The edge the cursor came in through (`ctl_enter`); `None` = implicit (trackpad / mirror input).
    edge: Option<Edge>,
    last_input: u64,
    /// Which edges lead back to where the pointer came from: edge, device ("" = the controller itself).
    doors: Vec<(Edge, String)>,
    /// It was told that another device moves the pointer too.
    shared: bool,
}

/// An implicit lease ends after this much quiet (§8.6), or this much with a button down.
pub const IMPLICIT_MS: u64 = 1500;
pub const BUTTON_WATCHDOG_MS: u64 = 5000;
/// A key held on one device while another one points.
pub const HELD_KEY_MS: u64 = 60_000;
/// Safety net: no message from the holder for this long releases everything.
pub const SILENT_MS: u64 = 10_000;
/// The push (pixels within half a second) that takes the pointer back where it came from: light, but reaching for something at
/// that edge stays here. Towards any other device it takes the same push as from this computer's own mouse.
pub const BACK_PX: f64 = 60.0;

/// What this computer knows about the devices around it (§8.6 "Passing on").
#[derive(Debug, Clone, Default)]
pub struct Around {
    pub layout: Layout,
    /// Connected devices that can be controlled.
    pub online: HashSet<String>,
    /// Those that can follow a pointer on to the next device (`ctl_pass`).
    pub passes: HashSet<String>,
    /// Computers whose keyboard can type along here (`kb_guest`).
    pub guests: HashSet<String>,
    /// How hard to push, from the settings.
    pub push: f64,
}

/// Where an edge leads; `to` None = the controller's own screen. `back`: the edge the pointer just came in by.
struct Exit {
    to: Option<String>,
    back: bool,
}

pub struct Target {
    /// The screen in pixels (all displays' bounding box); `None` when unknown (then edges can't be tracked).
    screen: Option<(f64, f64)>,
    lease: Option<Lease>,
    /// Where the cursor is, as far as we moved it (pixels).
    pos: (f64, f64),
    keys: Vec<u16>,
    buttons: Vec<u16>,
    /// Where and when the last click happened (for double-clicks).
    last_click: Option<((f64, f64), u64)>,
    /// A carried drag's ghost is showing (§8.8).
    ghost: Option<Ghost>,
    /// The pointer was last placed by a touch on the picture (`ptr_abs`), so `pos` is exactly where it is. Relative
    /// motion (a trackpad) goes through the desktop's acceleration, so after it `pos` is only an estimate.
    placed: bool,
    pub around: Around,
    push: EdgePush,
    push_edge: Option<Edge>,
    /// The last controller and the ways its pointer came, for when it comes round again.
    way_back: Option<(String, Vec<(Edge, String)>)>,
    /// §8.6 "Any keyboard": the computer the pointer came through, whose keyboard types here too; whose pointer it is, and
    /// when that last moved.
    guest: Option<(String, String, u64)>,
    /// Active single-monitor mirror bounds `(x, y, w, h)` per mirror sink peer (§8.7).
    mirror_bounds: HashMap<String, (f64, f64, f64, f64)>,
}

impl Target {
    pub fn new(screen: Option<(f64, f64)>) -> Target {
        Target { screen, lease: None, pos: (0.0, 0.0), keys: vec![], buttons: vec![], last_click: None, ghost: None, placed: false, around: Around::default(), push: EdgePush::default(), push_edge: None, way_back: None, guest: None, mirror_bounds: HashMap::new() }
    }

    /// Sets or clears the mirrored monitor's bounds `(x, y, w, h)` for `peer`, so `ptr_abs` lands on that monitor.
    pub fn set_mirror_bounds(&mut self, peer: &str, bounds: Option<(f64, f64, f64, f64)>) {
        match bounds {
            Some((x, y, w, h)) if w > 0.0 && h > 0.0 => {
                self.mirror_bounds.insert(peer.to_string(), (x, y, w, h));
            }
            _ => {
                self.mirror_bounds.remove(peer);
            }
        }
    }

    pub fn holder(&self) -> Option<&str> {
        self.lease.as_ref().map(|l| l.peer.as_str())
    }

    fn release_all(&mut self) -> Vec<Do> {
        let mut out: Vec<Do> = self.keys.drain(..).map(|code| Do::Inject(Input::Key { code, down: false })).collect();
        out.extend(self.buttons.drain(..).map(|code| Do::Inject(Input::Button { code, down: false })));
        out
    }

    fn tell_guest(to: &str, holder: Option<&str>) -> Do {
        let m = msg("kb_here").bool("on", holder.is_some());
        Do::Send { peer: to.into(), msg: match holder { Some(h) => m.str("for", h), None => m }.build() }
    }

    /// `holder`'s pointer came through `through`: the keyboard there types here too ("" = it came straight).
    fn welcome_keyboard(&mut self, through: &str, holder: &str, now: u64) -> Vec<Do> {
        let mut out = Vec::new();
        if let Some((old, _, _)) = self.guest.take().filter(|(g, _, _)| g != through) {
            out.push(Self::tell_guest(&old, None));
        }
        if through != holder && self.around.guests.contains(through) {
            self.guest = Some((through.into(), holder.into(), now));
            out.push(Self::tell_guest(through, Some(holder)));
        }
        out
    }

    fn end_lease(&mut self) -> Vec<Do> {
        let mut out = self.release_all();
        if let Some((g, _, _)) = self.guest.take() {
            out.push(Self::tell_guest(&g, None));
        }
        out.extend(self.push_off());
        if self.ghost.take().is_some() {
            out.push(Do::Ghost(None));
        }
        if self.lease.take().is_some() {
            out.push(Do::Status(None));
        }
        out
    }

    fn push_off(&mut self) -> Option<Do> {
        self.push = EdgePush::default();
        self.push_edge.take().map(|e| Do::Glow(e, 0.0))
    }

    /// The device this computer's arrangement has at `rel` along an edge: its controller, or a connected one.
    fn placed_on(&self, edge: Edge, rel: f64) -> Option<String> {
        let off = |p: &crate::edge::Placement| (p.start - rel).max(rel - p.end).max(0.0);
        // Alone it has the whole edge for a pointer that is passing on; sharing it, everyone has their part.
        let id = self.around.layout.all_on(edge).into_iter().min_by(|a, b| off(a.1).total_cmp(&off(b.1))).map(|(id, _)| id.to_string())?;
        (self.holder() == Some(&id) || self.around.online.contains(&id)).then_some(id)
    }

    /// The same rules as on Windows (Doors.At) and the Mac.
    fn exit(&self, edge: Edge, rel: f64) -> Option<Exit> {
        let l = self.lease.as_ref()?;
        let back = l.edge == Some(edge);
        let placed = self.placed_on(edge, rel);
        if let Some((_, d)) = l.doors.iter().find(|(e, _)| *e == edge) {
            let id = if d.is_empty() { &l.peer } else { d };
            let shares = self.around.layout.all_on(edge).iter().any(|(k, _)| k == id);
            if placed.as_ref().is_none_or(|p| p == id) || !shares {
                return Some(Exit { to: (!d.is_empty()).then(|| d.clone()), back });
            }
        }
        let p = placed?;
        Some(Exit { to: (p != l.peer).then_some(p), back: false })
    }

    /// The holder's pointer pushes `over` pixels out through `edge`. The message that sends it on its way, once it is meant.
    fn pushes(&mut self, edge: Edge, over: f64, rel: f64, now: u64) -> (Option<Value>, Option<Do>) {
        let Some(exit) = self.exit(edge, rel) else { return (None, self.push_off()) };
        let peer = self.holder().unwrap_or_default().to_string();
        if !exit.back && (self.ghost.is_some() || exit.to.is_some() && !self.around.passes.contains(&peer)) {
            return (None, self.push_off());
        }
        if self.push_edge != Some(edge) {
            self.push = EdgePush::default();
            self.push_edge = Some(edge);
        }
        match self.push.feed(now, over, if exit.back { BACK_PX } else { self.around.push.max(30.0) }) {
            Push::Cross => {}
            Push::Charging(level) => return (None, Some(Do::Glow(edge, level))),
            Push::Reset => return (None, self.push_off()),
        }
        // Along the part of the edge that the device over there has here.
        let along = |id: &str| match self.around.layout.map.get(id).filter(|p| p.edge == Some(edge)) {
            Some(p) => ((rel - p.start) / (p.end - p.start).max(0.05)).clamp(0.0, 1.0),
            None => rel,
        };
        let round = |v: f64| Value::from((v * 10000.0).round() / 10000.0);
        let leave = msg("ctl_leave").str("edge", edge.wire());
        let leave = match (&exit.to, exit.back) {
            (Some(to), _) => leave.str("to", to).value("rel", round(along(to))),
            (None, true) => leave.bool("home", true).value("rel", round(rel)),
            (None, false) => leave.bool("home", true).value("across", round(along(&peer))),
        };
        (Some(leave.build()), None)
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
                        Some(e) => Some(msg("ctl_leave").str("edge", e.wire()).num("rel", serde_json::Number::from_f64(0.5).unwrap()).build()),
                        None => None, // a trackpad or mirror that was in use goes on alongside
                    };
                    if let Some(leave) = leave {
                        out.push(Do::Send { peer: old.peer.clone(), msg: leave });
                        out.extend(self.release_all());
                    }
                    if self.ghost.take().is_some() {
                        out.push(Do::Ghost(None));
                    }
                }
                let edge = m.s("edge").and_then(Edge::parse);
                let rel = m.get("rel").and_then(|v| v.as_f64()).unwrap_or(0.5);
                // A new pointer starts over; one that only went round keeps knowing the ways it came.
                let (from, again) = (m.s("from").unwrap_or("").to_string(), m.b("again").unwrap_or(false));
                let mut doors = match self.lease.take() {
                    Some(l) if l.peer == peer && (!from.is_empty() || again) => l.doors,
                    _ => std::mem::take(&mut self.way_back).filter(|(p, _)| p == peer && (!from.is_empty() || again)).map(|(_, d)| d).unwrap_or_default(),
                };
                if let Some(e) = edge.filter(|_| !again) {
                    doors.retain(|(d, _)| *d != e);
                    doors.push((e, from.to_string()));
                }
                out.extend(self.push_off());
                self.lease = Some(Lease { peer: peer.into(), edge, last_input: now, doors, shared: false });
                if let (Some(e), Some(_)) = (edge, self.screen) {
                    self.pos = self.entry_point(e, rel);
                    out.push(Do::Inject(Input::Warp { x: self.pos.0, y: self.pos.1 }));
                }
                out.push(Do::Send { peer: peer.into(), msg: msg("ctl_ack").build() });
                out.extend(self.welcome_keyboard(&from, peer, now));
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
            // The keyboard of the computer the pointer came through: only that one, only while that pointer is here.
            "key" | "action" if m.s("for").is_some() => {
                if self.guest.as_ref().is_some_and(|(g, h, _)| g == peer && m.s("for") == Some(h) && self.holder() == Some(h)) {
                    self.input(peer, t, m, now)
                } else {
                    vec![Self::tell_guest(peer, None)]
                }
            }
            "ptr_move" | "ptr_abs" | "ptr_scroll" | "ptr_btn" | "ptr_click" | "key" | "action" => {
                let mut out = Vec::new();
                if t.starts_with("ptr_") {
                    if let Some((g, h, at)) = self.guest.as_mut().filter(|(_, h, _)| h == peer) {
                        // The hand is back at this pointer after a pause: so is the keyboard next to it.
                        if now.saturating_sub(*at) > 1500 {
                            out.push(Self::tell_guest(g, Some(h)));
                        }
                        *at = now;
                    }
                }
                match self.lease.as_mut() {
                    Some(l) if l.peer == peer => l.last_input = now,
                    // §8.6 "Together": another device joins in. One hand points here, the other types there.
                    Some(l) => {
                        if l.edge.is_none() {
                            l.last_input = now;
                        } else if !l.shared && matches!(t, "ptr_move" | "ptr_abs") {
                            // The holder reckons where its pointer is from its own moves; from now on that is wrong.
                            l.shared = true;
                            out.push(Do::Send { peer: l.peer.clone(), msg: msg("ctl_ack").bool("shared", true).build() });
                        }
                    }
                    None => {
                        self.lease = Some(Lease { peer: peer.into(), edge: None, last_input: now, doors: vec![], shared: false });
                        out.push(Do::Status(Some(name.into())));
                    }
                }
                out.extend(self.input(peer, t, m, now));
                out
            }
            _ => vec![],
        }
    }

    fn input(&mut self, peer: &str, t: &str, m: &Value, now: u64) -> Vec<Do> {
        let f = |k: &str| m.get(k).and_then(|v| v.as_f64());
        match t {
            "ptr_move" => {
                let (dx, dy) = (f("dx").unwrap_or(0.0), f("dy").unwrap_or(0.0));
                self.placed = false;
                let mut out = vec![Do::Inject(Input::Move { dx, dy })];
                if let Some((w, h)) = self.screen.filter(|_| self.holder() != Some(peer)) {
                    self.pos = ((self.pos.0 + dx).clamp(0.0, w - 1.0), (self.pos.1 + dy).clamp(0.0, h - 1.0));
                }
                if let (Some((w, h)), Some(_)) = (self.screen, self.lease.as_ref().filter(|l| l.peer == peer).and_then(|l| l.edge)) {
                    let (nx, ny) = (self.pos.0 + dx, self.pos.1 + dy);
                    self.pos = (nx.clamp(0.0, w - 1.0), ny.clamp(0.0, h - 1.0));
                    let over = |e: Edge| match e {
                        Edge::Left => -nx,
                        Edge::Right => nx - (w - 1.0),
                        Edge::Top => -ny,
                        Edge::Bottom => ny - (h - 1.0),
                    };
                    let pushed = Edge::ALL.into_iter().filter(|e| over(*e) > 0.0).max_by(|a, b| over(*a).total_cmp(&over(*b)));
                    match pushed {
                        // Dragging something (a selection, a window) to the edge is never a way out.
                        Some(edge) if self.buttons.is_empty() => {
                            let rel = if edge.vertical() { self.pos.1 / (h - 1.0).max(1.0) } else { self.pos.0 / (w - 1.0).max(1.0) };
                            let (leave, glow) = self.pushes(edge, over(edge), rel, now);
                            out.extend(glow);
                            if let Some(leave) = leave {
                                out.push(Do::Send { peer: peer.into(), msg: leave });
                                self.way_back = self.lease.as_ref().map(|l| (l.peer.clone(), l.doors.clone()));
                                out.extend(self.end_lease());
                            }
                        }
                        _ => {
                            // Away from the edge again: a little jitter is fine, more starts the push over.
                            if let Some(e) = self.push_edge {
                                let inward = -e.outward(dx, dy);
                                if inward > 0.0 && self.push.feed(now, -inward, 100.0) == Push::Reset {
                                    out.extend(self.push_off());
                                }
                            }
                        }
                    }
                }
                out
            }
            "ptr_abs" => match (self.mirror_bounds.get(peer).copied(), self.screen, f("x"), f("y")) {
                (Some((ox, oy, bw, bh)), _, Some(x), Some(y)) => {
                    self.pos = (ox + x.clamp(0.0, 1.0) * (bw - 1.0), oy + y.clamp(0.0, 1.0) * (bh - 1.0));
                    self.placed = true;
                    vec![Do::Inject(Input::Warp { x: self.pos.0, y: self.pos.1 })]
                }
                (None, Some((w, h)), Some(x), Some(y)) => {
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
        if self.push_edge.is_some() && self.push.faded(now) {
            return self.push_off().into_iter().collect();
        }
        let Some(l) = &self.lease else { return vec![] };
        let quiet = now.saturating_sub(l.last_input);
        let limit = match l.edge {
            Some(_) => SILENT_MS,
            None if !self.keys.is_empty() => HELD_KEY_MS,
            None if !self.buttons.is_empty() => BUTTON_WATCHDOG_MS,
            None => IMPLICIT_MS,
        };
        if quiet >= limit { self.end_lease() } else { vec![] }
    }

    /// The holder's session ended.
    pub fn peer_gone(&mut self, peer: &str) -> Vec<Do> {
        self.mirror_bounds.remove(peer);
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
        assert!(sent(&t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":-60,"dy":0}), 30)).is_empty(), "touching the edge stays here");
        let d = t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":-60,"dy":0}), 40);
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
        // Another device joins in and keeps it going.
        assert_eq!(t.on_message("pc", "PC", &json!({"t":"ptr_move","dx":1,"dy":1}), 100), vec![Do::Inject(Input::Move { dx: 1.0, dy: 1.0 })]);
        assert!(t.tick(1550).is_empty());
        assert!(t.tick(1650).contains(&Do::Status(None)));
        assert_eq!(t.holder(), None);
    }

    #[test]
    fn one_points_and_the_other_types() {
        // The PC's pointer came in by the right edge; the phone's trackpad works along with it.
        let mut t = between();
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"right","rel":0.5}), 0);
        let d = t.on_message("phone", "Pixel", &json!({"t":"ptr_move","dx":-300,"dy":0}), 10);
        assert_eq!(injects(&d), vec![Input::Move { dx: -300.0, dy: 0.0 }]);
        assert_eq!(sent(&d), vec![("mac".to_string(), json!({"t":"ctl_ack","shared":true}))], "the holder hears that its own reckoning is off");
        assert!(sent(&t.on_message("phone", "Pixel", &json!({"t":"ptr_move","dx":5,"dy":0}), 20)).is_empty(), "once");
        // ⌘/Ctrl held on one, a click from the other: both are just down.
        assert_eq!(injects(&t.on_message("mac", "Mac", &json!({"t":"key","hid":0xE0,"down":true,"mods":2}), 30)), vec![Input::Key { code: 29, down: true }]);
        assert_eq!(injects(&t.on_message("phone", "Pixel", &json!({"t":"ptr_click","b":0,"n":1}), 40)).len(), 4);
        // The phone's trackpad never pushes the other pointer out.
        assert!(sweep(&mut t, "phone", 20.0, 0.0, 100).is_none());
        assert_eq!(t.holder(), Some("mac"));
        assert!(t.on_message("phone", "Pixel", &json!({"t":"ctl_leave"}), 3000).is_empty());
        assert_eq!(t.holder(), Some("mac"));
    }

    #[test]
    fn a_push_wins_over_a_trackpad() {
        let mut t = Target::new(Some((1920.0, 1080.0)));
        t.on_message("phone", "Pixel", &json!({"t":"ptr_move","dx":3,"dy":4}), 0);
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"top","rel":0.1}), 10);
        assert_eq!(sent(&d), vec![("mac".to_string(), json!({"t":"ctl_ack"}))], "the trackpad goes on alongside, nobody is told off");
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

    /// Linux in the middle: the phone on its left, the Mac on its right.
    #[test]
    fn the_keyboard_it_passed_types_along() {
        let mut t = between();
        t.around.guests = ["pc".to_string()].into();
        let d = t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.5,"from":"pc"}), 0);
        assert!(sent(&d).contains(&("pc".into(), json!({"t":"kb_here","on":true,"for":"mac"}))), "{d:?}");
        let a = t.on_message("pc", "PC", &json!({"t":"key","hid":4,"down":true,"mods":0,"for":"mac"}), 10);
        assert_eq!(injects(&a), vec![Input::Key { code: 30, down: true }]);
        assert!(sent(&t.on_message("phone", "P", &json!({"t":"key","hid":4,"down":true,"for":"mac"}), 10)).contains(&("phone".into(), json!({"t":"kb_here","on":false}))));
        assert!(sent(&t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":1,"dy":0}), 1000)).is_empty());
        assert!(sent(&t.on_message("mac", "Mac", &json!({"t":"ptr_move","dx":1,"dy":0}), 4000)).contains(&("pc".into(), json!({"t":"kb_here","on":true,"for":"mac"}))), "back after a pause");
        assert!(sent(&t.on_message("mac", "Mac", &json!({"t":"ctl_leave"}), 4100)).contains(&("pc".into(), json!({"t":"kb_here","on":false}))));
    }

    fn between() -> Target {
        let mut t = Target::new(Some((1000.0, 800.0)));
        t.around.layout.set("phone", Some(Edge::Left), 0.0, 1.0, "Pixel");
        t.around.layout.set("mac", Some(Edge::Right), 0.0, 1.0, "Mac");
        t.around.online = ["phone", "mac"].map(String::from).into();
        t.around.passes = ["mac".to_string()].into();
        t.around.push = 100.0;
        t
    }

    /// Sweeps the pointer across and pushes; the `ctl_leave` it ends in, if any.
    fn sweep(t: &mut Target, peer: &str, dx: f64, dy: f64, from: u64) -> Option<Value> {
        (0..120).find_map(|i| sent(&t.on_message(peer, "x", &json!({"t":"ptr_move","dx":dx,"dy":dy}), from + i * 8)).into_iter().map(|s| s.1).find(|m| m["t"] == "ctl_leave"))
    }

    #[test]
    fn passes_a_pointer_on_to_the_next_device() {
        let mut t = between();
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"right","rel":0.5}), 0);
        let m = sweep(&mut t, "mac", -20.0, 0.0, 10).expect("out on the left");
        assert_eq!((m["edge"].as_str(), m["to"].as_str(), m["rel"].as_f64()), (Some("left"), Some("phone"), Some(0.5)));
        assert_eq!(t.holder(), None);
        // Back from the phone, then home to the Mac by the edge it first came in.
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.5,"from":"phone"}), 5000);
        let m = sweep(&mut t, "mac", 20.0, 0.0, 5010).expect("out on the right");
        assert_eq!((m["home"].as_bool(), m["to"].as_str()), (Some(true), None), "{m}");
    }

    #[test]
    fn closes_the_ring() {
        // The Mac's pointer comes round by the phone, through this computer's left edge: the right one is the Mac itself.
        let mut t = between();
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.25,"from":"phone"}), 0);
        let m = sweep(&mut t, "mac", 20.0, 0.0, 10).unwrap();
        assert_eq!((m["edge"].as_str(), m["home"].as_bool(), m["across"].as_f64()), (Some("right"), Some(true), Some(0.25)), "{m}");
        // And back the way it came leads to the phone.
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"left","rel":0.25,"from":"phone"}), 5000);
        let m = sweep(&mut t, "mac", -20.0, 0.0, 5010).unwrap();
        assert_eq!(m["to"], "phone");
    }

    #[test]
    fn walls_stay_walls() {
        let mut t = between();
        t.on_message("mac", "Mac", &json!({"t":"ctl_enter","edge":"right","rel":0.5}), 0);
        assert!(sweep(&mut t, "mac", 0.0, -20.0, 10).is_none(), "nobody above");
        t.around.online.remove("phone");
        assert!(sweep(&mut t, "mac", -20.0, 0.0, 2000).is_none(), "the phone is away");
        t.around.online.insert("phone".into());
        t.on_message("mac", "Mac", &json!({"t":"ptr_btn","b":0,"down":true}), 4000);
        assert!(sweep(&mut t, "mac", -20.0, 0.0, 4010).is_none(), "a drag never leaves");
        t.on_message("mac", "Mac", &json!({"t":"ptr_btn","b":0,"down":false}), 6000);
        t.around.passes.clear();
        assert!(sweep(&mut t, "mac", -20.0, 0.0, 6010).is_none(), "an older app can't go on");
        assert!(sweep(&mut t, "mac", 20.0, 0.0, 8000).is_some(), "but it can go back");
    }

    #[test]
    fn ptr_abs_maps_onto_mirrored_monitor_bounds() {
        let mut t = Target::new(Some((4480.0, 1440.0)));
        t.set_mirror_bounds("phone", Some((1920.0, 0.0, 2560.0, 1440.0)));
        let d0 = t.on_message("phone", "Pixel", &json!({"t":"ptr_abs","x":0.0,"y":0.0}), 0);
        assert_eq!(injects(&d0), vec![Input::Warp { x: 1920.0, y: 0.0 }]);
        let d1 = t.on_message("phone", "Pixel", &json!({"t":"ptr_abs","x":0.5,"y":1.0}), 10);
        assert_eq!(injects(&d1), vec![Input::Warp { x: 1920.0 + 1279.5, y: 1439.0 }]);
        // Clearing bounds reverts to whole screen.
        t.set_mirror_bounds("phone", None);
        let d2 = t.on_message("phone", "Pixel", &json!({"t":"ptr_abs","x":0.0,"y":0.0}), 20);
        assert_eq!(injects(&d2), vec![Input::Warp { x: 0.0, y: 0.0 }]);
    }
}
