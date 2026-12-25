//! Controlling another device through a screen edge (protocol.md §8.1, §8.2 capture intent, §8.6), this computer as
//! `ctl_source`: which device sits on which edge, when a push against an edge means "go over there", the hand-off
//! (`ctl_enter`, `ctl_ack` within 1.5 s), forwarding the mouse and keyboard, and every way back (moving back through
//! the edge, the target's `ctl_leave`, the recall keys, the device going away). Pure: the app feeds in the pointer, keys
//! and messages with the clock and carries out the [`Out`]s (grab, send, release).

use crate::chords::KeyChords;
pub use crate::control::Edge;
use crate::keys;
use protocol::message::{msg, Read};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

impl Edge {
    pub fn opposite(self) -> Edge {
        match self {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
        }
    }
    /// Left and right edges run top to bottom.
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
    /// How much of a motion goes out through this edge.
    pub fn outward(self, dx: f64, dy: f64) -> f64 {
        match self {
            Edge::Left => -dx,
            Edge::Right => dx,
            Edge::Top => -dy,
            Edge::Bottom => dy,
        }
    }
    pub const ALL: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
}

/// Corner/middle alignment presets along an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeAlign {
    Start,
    Middle,
    End,
}

/// Where a device sits around this screen: an edge (none = parked) and the part of it, as fractions of the edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub edge: Option<Edge>,
    pub start: f64,
    pub end: f64,
    pub name: String,
}

/// Every device's placement, by device id. At most one device per edge (§8.6).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub map: BTreeMap<String, Placement>,
}

impl Layout {
    pub fn from_json(v: &Value) -> Layout {
        let mut map = BTreeMap::new();
        for (id, p) in v.as_object().into_iter().flatten() {
            let f = |k: &str, d: f64| p.get(k).and_then(|v| v.as_f64()).unwrap_or(d).clamp(0.0, 1.0);
            map.insert(id.clone(), Placement { edge: p.s("edge").and_then(Edge::parse), start: f("start", 0.0), end: f("end", 1.0), name: p.s("name").unwrap_or("").into() });
        }
        Layout { map }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        for (id, p) in &self.map {
            m.insert(id.clone(), json!({"edge": p.edge.map(|e| e.wire()), "start": p.start, "end": p.end, "name": p.name}));
        }
        Value::Object(m)
    }

    /// The devices on `edge`, in order along it.
    pub fn all_on(&self, edge: Edge) -> Vec<(&str, &Placement)> {
        let mut v: Vec<_> = self.map.iter().filter(|(_, p)| p.edge == Some(edge)).map(|(id, p)| (id.as_str(), p)).collect();
        v.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        v
    }

    /// A device on `edge`, if any.
    pub fn on(&self, edge: Edge) -> Option<(&str, &Placement)> {
        self.map.iter().find(|(_, p)| p.edge == Some(edge)).map(|(id, p)| (id.as_str(), p))
    }

    /// Puts `id` on `edge` (None parks it) over `start..end`, §8.1 "Sharing an edge": a device that joins others there shares
    /// the edge with them in equal parts; making one longer or shorter moves the border to the next one; nobody ever
    /// disappears or overlaps. The same rules as on the Mac (Layout.place) and Windows (Arrange.Place).
    pub fn set(&mut self, id: &str, edge: Option<Edge>, start: f64, end: f64, name: &str) {
        const MIN: f64 = 0.1;
        let near = |a: f64, b: f64| (a - b).abs() < 0.011;
        let mid = |p: &Placement| (p.start + p.end) / 2.0;
        let old = self.map.get(id).cloned();
        let size = (end - start).abs().clamp(MIN, 1.0);
        let a0 = start.min(end).clamp(0.0, 1.0 - size);
        let others = |map: &std::collections::BTreeMap<String, Placement>, e: Edge| -> Vec<String> {
            let mut v: Vec<_> = map.iter().filter(|(o, p)| o.as_str() != id && p.edge == Some(e)).map(|(o, p)| (mid(p), o.clone())).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            v.into_iter().map(|(_, o)| o).collect()
        };
        if let Some((o, was)) = old.as_ref().and_then(|o| o.edge.map(|e| (o, e))).filter(|(_, e)| Some(*e) != edge) {
            // The one next to the gap it leaves takes it.
            let left = others(&self.map, was);
            if let Some(k) = left.iter().find(|k| near(self.map[*k].end, o.start)) {
                self.map.get_mut(k).unwrap().end = o.end;
            } else if let Some(k) = left.iter().find(|k| near(self.map[*k].start, o.end)) {
                self.map.get_mut(k).unwrap().start = o.start;
            }
        }
        self.map.insert(id.into(), Placement { edge, start: a0, end: a0 + size, name: name.into() });
        let Some(e) = edge else { return };
        let there = others(&self.map, e);
        if there.is_empty() {
            return;
        }
        let m = a0 + size / 2.0;
        let parts = |map: &mut std::collections::BTreeMap<String, Placement>, at: usize, equal: bool| {
            let mut row = there.clone();
            row.insert(at, id.into());
            let all: f64 = row.iter().map(|k| map[k].end - map[k].start).sum();
            let mut x = 0.0;
            for k in &row {
                let p = map.get_mut(k).unwrap();
                let own = p.end - p.start;
                let part = if equal { 1.0 / row.len() as f64 } else if all > 1.0 { own / all } else { own };
                p.start = x;
                p.end = (x + part).min(1.0);
                x += part;
            }
        };
        let Some(old) = old.filter(|o| o.edge == edge) else {
            let at = there.iter().position(|k| mid(&self.map[k]) > m).unwrap_or(there.len());
            parts(&mut self.map, at, true);
            return;
        };
        let was_mid = mid(&old);
        let (before, after): (Vec<String>, Vec<String>) = there.iter().cloned().partition(|k| mid(&self.map[k]) < was_mid);
        if (size - (old.end - old.start)).abs() < 0.005 {
            // Moved along the edge: past the middle of another one they change places, otherwise it stops at it.
            if before.iter().any(|k| mid(&self.map[k]) >= m) || after.iter().any(|k| mid(&self.map[k]) <= m) {
                let at = if m > was_mid {
                    there.iter().rposition(|k| mid(&self.map[k]) <= m).map_or(0, |i| i + 1)
                } else {
                    there.iter().position(|k| mid(&self.map[k]) >= m).unwrap_or(there.len())
                };
                parts(&mut self.map, at, false);
                return;
            }
            let lo = before.last().map_or(0.0, |k| self.map[k].end);
            let hi = after.first().map_or(1.0, |k| self.map[k].start);
            let a = a0.max(lo).min((hi - size).max(lo));
            let p = self.map.get_mut(id).unwrap();
            (p.start, p.end) = (a, a + size);
            return;
        }
        // Made longer or shorter: the border moves, and the next one with it.
        let (mut a, mut b) = (a0.max(before.len() as f64 * MIN), (a0 + size).min(1.0 - after.len() as f64 * MIN));
        if b - a < MIN {
            if before.is_empty() { b = a + MIN } else { a = b - MIN }
        }
        let p = self.map.get_mut(id).unwrap();
        (p.start, p.end) = (a, b);
        let (mut at, mut border) = (b, old.end);
        for k in &after {
            let p = self.map.get_mut(k).unwrap();
            if !near(p.start, border) && p.start >= at { break }
            let (e0, e1) = (p.end, p.end.max(at + MIN));
            (p.start, p.end) = (at, e1);
            if near(e0, e1) { break }
            (at, border) = (e1, e0);
        }
        (at, border) = (a, old.start);
        for k in before.iter().rev() {
            let p = self.map.get_mut(k).unwrap();
            if !near(p.end, border) && p.end <= at { break }
            let (s0, s1) = (p.start, p.start.min(at - MIN));
            (p.start, p.end) = (s1, at);
            if near(s0, s1) { break }
            (at, border) = (s1, s0);
        }
    }

    /// A device seen for the first time gets a free right or left edge over its middle half (§8.1: never the top or
    /// bottom on its own). True when something changed.
    pub fn auto_assign(&mut self, id: &str, name: &str) -> bool {
        if let Some(p) = self.map.get_mut(id) {
            if p.name != name {
                p.name = name.into();
                return true;
            }
            return false;
        }
        let free = [Edge::Right, Edge::Left].into_iter().find(|e| self.on(*e).is_none());
        self.map.insert(id.into(), Placement { edge: free, start: 0.25, end: 0.75, name: name.into() });
        true
    }

    /// Snaps `id` to the start, middle, or end of its current edge while keeping its size (shrinking full-edge
    /// placements to half so alignment has an effect).
    pub fn align(&mut self, id: &str, align: EdgeAlign) {
        let Some(p) = self.map.get(id).cloned() else { return };
        let Some(edge) = p.edge else { return };
        let cur = (p.end - p.start).clamp(0.1, 1.0);
        let size = if cur >= 0.99 { 0.5 } else { cur };
        let (a, b) = match align {
            EdgeAlign::Start => (0.0, size),
            EdgeAlign::Middle => ((1.0 - size) / 2.0, (1.0 + size) / 2.0),
            EdgeAlign::End => (1.0 - size, 1.0),
        };
        self.set(id, Some(edge), a, b, &p.name);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        self.map.remove(id).is_some()
    }
}

/// Whether a push against an edge means "go to the device over there" (§8.2), the same rules as the Mac's EdgePush:
/// `threshold` of outward motion within half a second (a flick), or a steady push without a break (a slow, deliberate
/// one). A little inward jitter doesn't start over; brushing the edge never crosses. Times in milliseconds.
#[derive(Debug, Clone, Default)]
pub struct EdgePush {
    samples: Vec<(u64, f64)>,
    since: Option<u64>,
    last: Option<u64>,
    total: f64,
    inward: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push {
    /// 0…1.
    Charging(f64),
    Cross,
    Reset,
}

impl EdgePush {
    pub const WINDOW: u64 = 500;
    pub const GAP: u64 = 180;
    pub const JITTER: f64 = 6.0;
    pub const STEADY_MIN: f64 = 14.0;

    /// How long a steady push takes (Easy 60 → 250 ms, Normal 100 → 350 ms, Firm 160 → 500 ms).
    pub fn dwell(threshold: f64) -> u64 {
        ((0.1 + threshold * 0.0025).clamp(0.2, 0.6) * 1000.0) as u64
    }

    pub fn feed(&mut self, t: u64, push: f64, threshold: f64) -> Push {
        if push < 0.0 {
            self.inward += -push;
            if self.inward > Self::JITTER {
                *self = EdgePush::default();
                return Push::Reset;
            }
            return Push::Charging(self.level(t, threshold));
        }
        if push == 0.0 {
            return Push::Charging(self.level(t, threshold));
        }
        if self.last.is_some_and(|l| t.saturating_sub(l) > Self::GAP) {
            self.since = None;
        }
        if self.since.is_none() {
            self.since = Some(t);
            self.total = 0.0;
            self.inward = 0.0;
        }
        self.last = Some(t);
        self.total += push;
        self.samples.push((t, push));
        self.samples.retain(|(at, _)| t.saturating_sub(*at) <= Self::WINDOW);
        let sum: f64 = self.samples.iter().map(|s| s.1).sum();
        let steady = self.since.is_some_and(|s| t.saturating_sub(s) >= Self::dwell(threshold)) && self.total >= Self::STEADY_MIN;
        if sum >= threshold || steady {
            *self = EdgePush::default();
            return Push::Cross;
        }
        Push::Charging(self.level(t, threshold))
    }

    /// Nothing pushed for half a second: the charge has faded.
    pub fn faded(&self, t: u64) -> bool {
        self.last.is_none_or(|l| t.saturating_sub(l) > Self::WINDOW)
    }

    fn level(&self, t: u64, threshold: f64) -> f64 {
        let fast = self.samples.iter().filter(|s| t.saturating_sub(s.0) <= Self::WINDOW).map(|s| s.1).sum::<f64>() / threshold;
        let steady = self.since.map_or(0.0, |s| (t.saturating_sub(s) as f64 / Self::dwell(threshold) as f64).min(self.total / Self::STEADY_MIN));
        fast.max(steady).clamp(0.0, 1.0)
    }
}

/// What the app does.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Send { peer: String, msg: Value },
    /// Take the mouse and keyboard; the cursor stays where it is, visible, until [`Out::Hide`].
    Grab,
    /// The target's cursor is up: hide this one.
    Hide,
    /// Give the mouse and keyboard back, the cursor at this point.
    Release { x: f64, y: f64 },
    /// "Controlling <name>", or nothing.
    Status(Option<String>),
    /// Tell the user something went wrong.
    Notice(String),
    /// §8.6 "Any keyboard": take only the keyboard (it types on `to`), or give it back.
    Keyboard { to: Option<String> },
    /// §8.8: show the invisible drop strip on the device's part of `edge` (pixels along it) while a drag is held near
    /// it, so dragged files can be carried; `None` hides it.
    Strip(Option<(Edge, f64, f64)>),
    /// §8.8: crossed while carrying files: keep the pointer on the strip (the file manager's drag stays alive) and send
    /// the mouse's motion over; the drop comes back as [`Controller::dropped`].
    Carry,
    /// §8.8: send these files to the device (a normal transfer, right after `drag_drop`).
    SendFiles { peer: String, name: String, paths: Vec<String> },
    /// Light the edge while a push charges: the device's part of `edge` (pixels along it, `from..to`), filled to
    /// `level` (0…1); 0 = off.
    Glow { edge: Edge, from: f64, to: f64, level: f64 },
}

/// A file being dragged on this computer (§8.8).
#[derive(Debug, Clone, PartialEq)]
pub struct CarryFile {
    pub path: String,
    pub name: String,
    /// image, video, audio, folder or file.
    pub kind: String,
    pub size: u64,
}

/// §8.1 timings.
pub const ACK_MS: u64 = 1500;
pub const REFUSED_MS: u64 = 5000;
pub const RETURN_MS: u64 = 700;
/// How far back through the entry edge the cursor goes before it comes home even if the target says nothing (pixels). It
/// normally does, much sooner.
pub const RETURN_SLACK: f64 = 200.0;
/// Moves are sent at most this often (about 120 a second, §8.2).
pub const MOVE_MS: u64 = 8;

struct Session {
    peer: String,
    name: String,
    edge: Edge,
    span: (f64, f64),
    anchor: (f64, f64),
    started: u64,
    acked: bool,
    depth: f64,
    lateral: f64,
    /// Carrying dragged files (§8.8): the carry's id.
    carrying: Option<u64>,
    /// The edge of the device before this one that the pointer left by: `edge` at first, another after it went on (§8.6).
    out: Edge,
    /// Where along that edge it went on.
    rel: f64,
    /// The device it came from, and the edge of this one that leads back to it. None = straight from this computer.
    back: Option<(String, Edge)>,
    /// Another device moves the target's pointer too: `depth` no longer holds.
    shared: bool,
}

/// This computer's keyboard types on `to`, where `holder`'s pointer went through here (§8.6 "Any keyboard").
struct Lend {
    to: String,
    holder: String,
    /// How far this computer's own mouse moved lately: a hand on it brings the keyboard back.
    moved: f64,
    moved_at: u64,
}

/// This much of this computer's own mouse gives its keyboard back; less is a brush of the palm.
const LEND_PX: f64 = 60.0;

pub struct Controller {
    pub layout: Layout,
    pub threshold: f64,
    /// The screen in pixels (all displays together).
    pub screen: (f64, f64),
    /// Shortcuts keep this computer's meaning on a Mac (Ctrl+C is ⌘C).
    pub home_shortcuts: bool,
    online: HashMap<String, (String, String)>,
    push: EdgePush,
    push_edge: Option<Edge>,
    returned: Option<(Edge, u64)>,
    refused: HashMap<String, u64>,
    session: Option<Session>,
    controlled: bool,
    chords: Option<KeyChords>,
    down: Vec<u32>,
    buttons: Vec<u8>,
    pending: (f64, f64),
    last_move: u64,
    escapes: Vec<u64>,
    /// The edge glowing now, if any.
    glow: Option<Edge>,
    /// Devices that take dragged files (`drag_files`).
    drag_peers: std::collections::HashSet<String>,
    /// Files being dragged on this computer that reached the drop strip (§8.8).
    armed: Vec<CarryFile>,
    strip: Option<Edge>,
    next_carry: u64,
    lend: Option<Lend>,
    /// The latest time any call brought (for the edge's quiet time after coming home).
    clock: u64,
}

impl Controller {
    pub fn new(layout: Layout, screen: (f64, f64)) -> Controller {
        Controller {
            layout,
            threshold: 100.0,
            screen,
            home_shortcuts: true,
            online: HashMap::new(),
            push: EdgePush::default(),
            push_edge: None,
            returned: None,
            refused: HashMap::new(),
            session: None,
            controlled: false,
            chords: None,
            down: vec![],
            buttons: vec![],
            pending: (0.0, 0.0),
            last_move: 0,
            escapes: vec![],
            clock: 0,
            lend: None,
            glow: None,
            drag_peers: Default::default(),
            armed: vec![],
            strip: None,
            next_carry: 0,
        }
    }

    pub fn capturing(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.peer.as_str())
    }

    /// A device that takes the mouse and keyboard (`ctl_target`) is connected. True when the layout changed (save it).
    pub fn peer_ready(&mut self, id: &str, name: &str, plat: &str) -> bool {
        self.online.insert(id.into(), (name.into(), plat.into()));
        self.layout.auto_assign(id, name)
    }

    /// The device takes dragged files (`drag_files` and `xfer` in its caps).
    pub fn peer_takes_drops(&mut self, id: &str, yes: bool) {
        if yes {
            self.drag_peers.insert(id.into());
        } else {
            self.drag_peers.remove(id);
        }
    }

    /// The files of a drag that reached the drop strip (empty: it left again).
    pub fn drag_files(&mut self, files: Vec<CarryFile>) {
        self.armed = files;
    }

    fn strip_off(&mut self) -> Vec<Out> {
        self.armed.clear();
        match self.strip.take() {
            Some(_) => vec![Out::Strip(None)],
            None => vec![],
        }
    }

    /// The carried files were dropped on the strip (`paths`, from the file manager).
    pub fn dropped(&mut self, paths: Vec<String>) -> Vec<Out> {
        let carrying = self.session.as_ref().and_then(|s| s.carrying.map(|id| (id, s.peer.clone(), s.name.clone())));
        let mut out = self.strip_off();
        if let Some((id, peer, name)) = carrying {
            if let Some(s) = self.session.as_mut() {
                s.carrying = None;
            }
            out.extend([
                Out::Send { peer: peer.clone(), msg: json!({"t":"drag_drop","id":id}) },
                Out::SendFiles { peer, name, paths },
                // The drag is over here: controlling goes on as usual, the pointer and keyboard taken.
                Out::Grab,
            ]);
        }
        out
    }

    pub fn peer_gone(&mut self, id: &str) -> Vec<Out> {
        self.online.remove(id);
        self.drag_peers.remove(id);
        if self.lend.as_ref().is_some_and(|l| l.to == id || l.holder == id) {
            return self.end_lend();
        }
        if self.capturing() == Some(id) {
            let s = self.session.as_ref().unwrap();
            let at = edge_point(self.screen, s.edge, s.home_along(), s.span);
            return self.end(at, false);
        }
        vec![]
    }

    /// The pointer goes on from the device it is on to another one without coming home first (§8.6 "Passing on"). This
    /// computer's cursor stays hidden; coming home later shows it at the edge it first went out by.
    fn hop(&mut self, to: &str, out_by: Edge, rel: f64, again: bool, now: u64) -> Vec<Out> {
        let Some(s) = self.session.as_mut() else { return vec![] };
        let (name, plat) = self.online.get(to).cloned().unwrap_or_default();
        let from = std::mem::replace(&mut s.peer, to.into());
        s.name = name.clone();
        (s.started, s.acked, s.depth, s.lateral, s.out, s.shared) = (now, false, 0.0, 0.0, out_by, false);
        s.rel = (rel.clamp(0.0, 1.0) * 10000.0).round() / 10000.0;
        let mut enter = json!({"t":"ctl_enter","edge":out_by.opposite().wire(),"rel":s.rel});
        if again {
            enter["again"] = json!(true);
        } else {
            enter["from"] = json!(from);
            s.back = Some((from, out_by.opposite()));
        }
        // Whatever is held belongs to the device it left (that one let go of it already).
        self.chords = KeyChords::for_target(&plat, self.home_shortcuts);
        self.down.clear();
        self.buttons.clear();
        self.pending = (0.0, 0.0);
        self.escapes.clear();
        vec![Out::Send { peer: to.into(), msg: enter }, Out::Status(Some(name))]
    }

    pub fn is_online(&self, id: &str) -> bool {
        self.online.contains_key(id)
    }

    /// This computer is being controlled (§8.6: no chaining): stops a capture and doesn't start one.
    pub fn set_controlled(&mut self, yes: bool) -> Vec<Out> {
        self.controlled = yes;
        if yes && self.lend.is_some() {
            return self.end_lend();
        }
        match self.session.as_ref() {
            Some(s) if yes => {
                let at = edge_point(self.screen, s.edge, s.home_along(), s.span);
                self.end(at, true)
            }
            _ => vec![],
        }
    }

    /// The edge `(x, y)` sits on, outward first for a corner.
    fn edges_at(&self, x: f64, y: f64) -> Vec<Edge> {
        let (w, h) = self.screen;
        Edge::ALL
            .into_iter()
            .filter(|e| match e {
                Edge::Left => x <= 0.5,
                Edge::Right => x >= w - 1.5,
                Edge::Top => y <= 0.5,
                Edge::Bottom => y >= h - 1.5,
            })
            .collect()
    }

    fn span(&self, edge: Edge, p: &Placement) -> (f64, f64) {
        let len = if edge.vertical() { self.screen.1 } else { self.screen.0 };
        (p.start * len, p.end * len)
    }


    /// The pointer is at `(x, y)` and the mouse moved `(dx, dy)` (raw, even when the pointer is pinned on an edge).
    /// `button` = a button is held (a drag never crosses).
    pub fn motion(&mut self, x: f64, y: f64, dx: f64, dy: f64, button: bool, now: u64) -> Vec<Out> {
        self.clock = self.clock.max(now);
        if let Some(l) = self.lend.as_mut() {
            l.moved = if now.saturating_sub(l.moved_at) > 700 { 0.0 } else { l.moved + dx.abs() + dy.abs() };
            l.moved_at = now;
            return if l.moved > LEND_PX { self.end_lend() } else { vec![] };
        }
        if self.session.is_some() || self.controlled {
            self.push = EdgePush::default();
            return self.glow_off();
        }
        let mut pre = Vec::new();
        if !button {
            pre = self.strip_off();
        }
        let hit = self.edges_at(x, y).into_iter().flat_map(|e| self.layout.all_on(e).into_iter().map(move |d| (e, d))).find_map(|(e, (id, p))| {
            let span = self.span(e, p);
            let along = if e.vertical() { y } else { x };
            // §8.8: a held button only crosses carrying files, to a device that takes them.
            let ok = self.online.contains_key(id)
                && (!button || self.drag_peers.contains(id))
                && along >= span.0
                && along <= span.1
                && self.refused.get(id).is_none_or(|t| now.saturating_sub(*t) >= REFUSED_MS)
                && self.returned.is_none_or(|(re, t)| re != e || now.saturating_sub(t) >= RETURN_MS);
            ok.then(|| (e, id.to_string(), span, along))
        });
        let Some((edge, peer, span, along)) = hit else {
            self.push = EdgePush::default();
            self.push_edge = None;
            pre.extend(self.glow_off());
            if button {
                pre.extend(self.strip_off());
            }
            return pre;
        };
        if button {
            if self.strip != Some(edge) {
                self.strip = Some(edge);
                pre.push(Out::Strip(Some((edge, span.0, span.1))));
            }
            if self.armed.is_empty() {
                // A drag without files (a selection, a window) never crosses.
                self.push = EdgePush::default();
                return pre;
            }
        }
        if self.push_edge != Some(edge) {
            self.push = EdgePush::default();
            self.push_edge = Some(edge);
        }
        match self.push.feed(now, edge.outward(dx, dy), self.threshold) {
            Push::Cross => {}
            Push::Charging(level) if level > 0.0 => {
                self.glow = Some(edge);
                pre.push(Out::Glow { edge, from: span.0, to: span.1, level });
                return pre;
            }
            _ => {
                pre.extend(self.glow_off());
                return pre;
            }
        }
        self.push_edge = None;
        let mut out = pre;
        out.extend(self.glow_off());
        let (name, plat) = self.online.get(&peer).cloned().unwrap_or_default();
        let rel = ((along - span.0) / (span.1 - span.0).max(1.0)).clamp(0.0, 1.0);
        let carrying = (button && !self.armed.is_empty()).then(|| {
            self.next_carry += 1;
            self.next_carry
        });
        self.session = Some(Session { peer: peer.clone(), name: name.clone(), edge, span, anchor: (x, y), started: now, acked: false, depth: 0.0, lateral: 0.0, carrying, out: edge, rel, back: None, shared: false });
        self.chords = KeyChords::for_target(&plat, self.home_shortcuts);
        self.down.clear();
        self.buttons.clear();
        self.pending = (0.0, 0.0);
        self.escapes.clear();
        let rel = (rel * 10000.0).round() / 10000.0;
        out.push(if carrying.is_some() { Out::Carry } else { Out::Grab });
        out.push(Out::Send { peer: peer.clone(), msg: json!({"t":"ctl_enter","edge":edge.opposite().wire(),"rel":rel}) });
        if let Some(id) = carrying {
            // §8.8: right after ctl_enter, before the ack.
            let f = &self.armed;
            out.push(Out::Send {
                peer: peer.clone(),
                msg: json!({"t":"drag_carry","id":id,"names":f.iter().take(3).map(|x| x.name.clone()).collect::<Vec<_>>(),
                    "kinds":f.iter().take(3).map(|x| x.kind.clone()).collect::<Vec<_>>(),"count":f.len(),"totalBytes":f.iter().map(|x| x.size).sum::<u64>()}),
            });
        }
        out.push(Out::Status(Some(name)));
        out
    }

    fn glow_off(&mut self) -> Vec<Out> {
        match self.glow.take() {
            Some(edge) => vec![Out::Glow { edge, from: 0.0, to: 0.0, level: 0.0 }],
            None => vec![],
        }
    }

    /// Where devices that are online sit: edge, start, end (fractions of the edge). Only there can the pointer cross
    /// (Wayland asks the desktop to catch it there).
    pub fn live_edges(&self) -> Vec<(Edge, f64, f64)> {
        Edge::ALL
            .into_iter()
            .flat_map(|e| self.layout.all_on(e).into_iter().filter(|(id, _)| self.online.contains_key(*id)).map(move |(_, p)| (e, p.start, p.end)))
            .collect()
    }

    /// The mouse moved while controlling (pixels, with the desktop's acceleration).
    pub fn moved(&mut self, dx: f64, dy: f64, now: u64) -> Vec<Out> {
        self.clock = self.clock.max(now);
        let Some(s) = self.session.as_mut() else { return vec![] };
        self.pending.0 += dx;
        self.pending.1 += dy;
        s.depth = (s.depth + s.out.outward(dx, dy)).min(4000.0);
        s.lateral += if s.out.vertical() { dy } else { dx };
        // After going on, only the devices themselves know where the pointer is: they say when it leaves.
        if s.depth <= -RETURN_SLACK && s.back.is_none() && !s.shared && self.buttons.is_empty() {
            let at = edge_point(self.screen, s.edge, s.home_along(), s.span);
            let mut out = self.flush();
            out.extend(self.end(at, true));
            return out;
        }
        if now.saturating_sub(self.last_move) >= MOVE_MS {
            self.last_move = now;
            return self.flush();
        }
        vec![]
    }

    fn flush(&mut self) -> Vec<Out> {
        let (dx, dy) = std::mem::take(&mut self.pending);
        match self.session.as_ref() {
            Some(s) if dx != 0.0 || dy != 0.0 => {
                let r = |v: f64| (v * 100.0).round() / 100.0;
                vec![Out::Send { peer: s.peer.clone(), msg: json!({"t":"ptr_move","dx":r(dx),"dy":r(dy)}) }]
            }
            _ => vec![],
        }
    }

    /// A button while controlling: 0 left, 1 right, 2 middle.
    pub fn button(&mut self, b: u8, down: bool) -> Vec<Out> {
        let Some(peer) = self.session.as_ref().map(|s| s.peer.clone()) else { return vec![] };
        if b > 2 || down == self.buttons.contains(&b) {
            return vec![];
        }
        if down {
            self.buttons.push(b);
        } else {
            self.buttons.retain(|x| *x != b);
        }
        let mut out = self.flush();
        out.push(Out::Send { peer, msg: json!({"t":"ptr_btn","b":b,"down":down}) });
        out
    }

    /// Scrolling while controlling, as content motion (+dy = content up = wheel down): wheel notches, or pixels
    /// (`px`, a touchpad).
    pub fn scroll(&mut self, dx: f64, dy: f64, px: bool) -> Vec<Out> {
        let Some(peer) = self.session.as_ref().map(|s| s.peer.clone()) else { return vec![] };
        let mut out = self.flush();
        out.push(Out::Send { peer, msg: json!({"t":"ptr_scroll","dx":dx,"dy":dy,"px":px}) });
        out
    }

    /// A key while controlling (Linux key code). Ctrl+Alt+Super+Esc, or Esc three times quickly, comes home.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> Vec<Out> {
        self.clock = self.clock.max(now);
        let (peer, holder) = match (&self.session, &self.lend) {
            (Some(s), _) => (s.peer.clone(), None),
            (None, Some(l)) => (l.to.clone(), Some(l.holder.clone())),
            _ => return vec![],
        };
        let Some(hid) = keys::evdev_to_hid(code) else { return vec![] };
        let android = self.online.get(&peer).is_some_and(|(_, p)| p == "android");
        let repeat = down && self.down.contains(&hid);
        if down && !repeat {
            self.down.push(hid);
        } else if !down {
            self.down.retain(|h| *h != hid);
        }
        if down && !repeat && hid == 0x29 {
            let chord = [0xE0, 0xE2, 0xE3].iter().all(|m| self.down.contains(m) || self.down.contains(&(m + 4)));
            self.escapes.retain(|t| now.saturating_sub(*t) < 800);
            self.escapes.push(now);
            if chord || self.escapes.len() >= 3 {
                return if holder.is_some() { self.end_lend() } else { self.recall() };
            }
        }
        let pairs = match self.chords.as_mut() {
            Some(c) => c.key(hid, down),
            None => vec![(hid, down)],
        };
        let mods = match &self.chords {
            Some(c) => c.mods(),
            None => keys::mods_of(&self.down),
        };
        let shift = mods & 1 != 0;
        pairs
            .into_iter()
            .map(|(h, d)| {
                let mut m = json!({"t":"key","hid":h,"down":d,"mods":mods});
                if repeat && h == hid {
                    m["rep"] = json!(true);
                }
                // Targets that type text (a phone) need the character; never while a shortcut is held.
                if android && d && h == hid && mods & (2 | 8) == 0 {
                    if let Some(t) = keys::us_text(h, shift) {
                        m["text"] = json!(t);
                    }
                }
                if let Some(h) = &holder {
                    m["for"] = json!(h);
                }
                Out::Send { peer: peer.clone(), msg: m }
            })
            .collect()
    }

    /// §8.6: a device says that the pointer of `holder`, which went through here, is on it now (or left again).
    pub fn keyboard_here(&mut self, from: &str, on: bool, holder: &str) -> Vec<Out> {
        if !on || holder.is_empty() {
            return if self.lend.as_ref().is_some_and(|l| l.to == from) { self.end_lend() } else { vec![] };
        }
        let same = self.lend.as_ref().is_some_and(|l| l.to == from && l.holder == holder);
        let Some((name, plat)) = self.online.get(from).cloned() else { return vec![] };
        if same || self.session.is_some() || self.controlled {
            return vec![];
        }
        let mut out = self.end_lend();
        self.lend = Some(Lend { to: from.into(), holder: holder.into(), moved: 0.0, moved_at: self.clock });
        self.chords = KeyChords::for_target(&plat, self.home_shortcuts);
        self.down.clear();
        self.escapes.clear();
        out.push(Out::Keyboard { to: Some(name) });
        out
    }

    /// The keyboard is this computer's again; what it held there is let go.
    pub fn end_lend(&mut self) -> Vec<Out> {
        let Some(l) = self.lend.take() else { return vec![] };
        let mut out: Vec<Out> = match self.chords.as_mut() {
            Some(c) => c.release_all().into_iter().map(|(h, _)| h).collect(),
            None => std::mem::take(&mut self.down),
        }
        .into_iter()
        .map(|h| Out::Send { peer: l.to.clone(), msg: json!({"t":"key","hid":h,"down":false,"mods":0,"for":l.holder}) })
        .collect();
        self.down.clear();
        self.chords = None;
        out.push(Out::Keyboard { to: None });
        out
    }

    /// This computer's own mouse was clicked.
    pub fn clicked(&mut self) -> Vec<Out> {
        self.end_lend()
    }

    /// Come home now (the recall keys).
    pub fn recall(&mut self) -> Vec<Out> {
        let Some(s) = self.session.as_ref() else { return vec![] };
        let at = edge_point(self.screen, s.edge, s.home_along(), s.span);
        self.end(at, true)
    }

    pub fn on_message(&mut self, peer: &str, m: &Value, now: u64) -> Vec<Out> {
        self.clock = self.clock.max(now);
        let Some(s) = self.session.as_mut().filter(|s| s.peer == peer) else { return vec![] };
        match m.t() {
            Some("ctl_ack") if m.b("shared").unwrap_or(false) => {
                s.shared = true;
                vec![]
            }
            Some("ctl_ack") if !s.acked => {
                s.acked = true;
                vec![Out::Hide]
            }
            Some("ctl_leave") => {
                let reason = m.s("reason").map(str::to_string);
                let home = m.b("home").unwrap_or(false);
                let by = m.s("edge").and_then(Edge::parse);
                if reason.is_none() && s.carrying.is_none() {
                    let rel = m.get("rel").and_then(|v| v.as_f64());
                    if let (Some(to), Some(by)) = (m.s("to"), by) {
                        // §8.6 "Passing on": out through another edge, on to the device there.
                        let to = to.to_string();
                        let refused = self.refused.get(&to).is_some_and(|t| now.saturating_sub(*t) < REFUSED_MS);
                        if self.online.contains_key(&to) && !refused {
                            return self.hop(&to, by, rel.unwrap_or(0.5), false, now);
                        }
                        let mut out = self.hop(peer, by.opposite(), rel.unwrap_or(0.5), true, now);
                        out.push(Out::Notice("The device on that side isn't connected to this computer".into()));
                        return out;
                    }
                    // A phone or an older app only says "gone": back to the device before it.
                    if let Some((to, by)) = s.back.clone().filter(|(to, _)| !home && self.online.contains_key(to)) {
                        let rel = rel.unwrap_or(s.rel);
                        return self.hop(&to, by, rel, false, now);
                    }
                }
                // Round the ring: it left that device by another edge than it came in by, so it arrives on the side of this
                // screen where that device sits, not where it once went out (from there one more push would lead round again).
                if let (true, Some(by), Some(across)) = (home, by, m.get("across").and_then(|v| v.as_f64())) {
                    if let Some(p) = self.layout.map.get(peer).filter(|p| p.edge == Some(by.opposite())).cloned() {
                        let side = by.opposite();
                        let span = self.span(side, &p);
                        let at = edge_point(self.screen, side, span.0 + across.clamp(0.0, 1.0) * (span.1 - span.0), span);
                        let out = self.end(at, false);
                        self.returned = Some((side, self.clock));
                        return out;
                    }
                }
                let (edge, span) = (s.edge, s.span);
                let along = match m.get("rel").and_then(|v| v.as_f64()) {
                    Some(rel) => span.0 + rel.clamp(0.0, 1.0) * (span.1 - span.0),
                    None => s.home_along(),
                };
                let name = s.name.clone();
                let at = edge_point(self.screen, edge, along, span);
                let mut out = self.end(at, false);
                if reason.as_deref() == Some("unavailable") {
                    self.refused.insert(peer.into(), now);
                    out.push(Out::Notice(format!("{name} isn't ready to be controlled")));
                }
                out
            }
            Some("ctl_busy") => {
                let holder = m.s("holder").unwrap_or("another device").to_string();
                let name = s.name.clone();
                let at = edge_point(self.screen, s.edge, s.home_along(), s.span);
                let mut out = self.end(at, false);
                out.push(Out::Notice(format!("{name} is being controlled by {holder}")));
                out
            }
            _ => vec![],
        }
    }

    /// Call often (every few milliseconds while controlling): sends waiting moves, gives up on a silent target.
    pub fn tick(&mut self, now: u64) -> Vec<Out> {
        self.clock = self.clock.max(now);
        if self.glow.is_some() && self.push.faded(now) {
            self.push = EdgePush::default();
            return self.glow_off();
        }
        let Some(s) = self.session.as_ref() else { return vec![] };
        if !s.acked && now.saturating_sub(s.started) > ACK_MS {
            let (peer, name, anchor) = (s.peer.clone(), s.name.clone(), s.anchor);
            self.refused.insert(peer, now);
            let mut out = self.end(anchor, true);
            out.push(Out::Notice(format!("{name} isn't ready to be controlled")));
            return out;
        }
        if now.saturating_sub(self.last_move) >= MOVE_MS && self.pending != (0.0, 0.0) {
            self.last_move = now;
            return self.flush();
        }
        vec![]
    }

    fn end(&mut self, at: (f64, f64), send_leave: bool) -> Vec<Out> {
        let Some(s) = self.session.take() else { return vec![] };
        let mut out = Vec::new();
        if let Some(id) = s.carrying {
            // §8.8: the carry ends without a drop; the drag goes on here.
            out.push(Out::Send { peer: s.peer.clone(), msg: json!({"t":"drag_cancel","id":id}) });
        }
        out.extend(self.strip_off());
        if send_leave {
            out.push(Out::Send { peer: s.peer.clone(), msg: msg("ctl_leave").build() });
        }
        self.returned = Some((s.edge, self.clock));
        self.down.clear();
        self.buttons.clear();
        self.pending = (0.0, 0.0);
        self.chords = None;
        out.push(Out::Release { x: at.0, y: at.1 });
        out.push(Out::Status(None));
        out
    }
}

/// Where the cursor comes home: on `edge` at `along` (kept within the device's span), a little inside the screen.
fn edge_point(screen: (f64, f64), edge: Edge, along: f64, span: (f64, f64)) -> (f64, f64) {
    let (w, h) = screen;
    let a = along.clamp(span.0, (span.1 - 1.0).max(span.0));
    let inset = 8.0;
    match edge {
        Edge::Left => (inset, a),
        Edge::Right => (w - 1.0 - inset, a),
        Edge::Top => (a, inset),
        Edge::Bottom => (a, h - 1.0 - inset),
    }
}

impl Session {
    /// Where along its edge the cursor comes home: the sideways way on this device counts, not on the ones after it.
    fn home_along(&self) -> f64 {
        self.anchor_along() + if self.back.is_none() { self.lateral } else { 0.0 }
    }

    fn anchor_along(&self) -> f64 {
        if self.edge.vertical() {
            self.anchor.1
        } else {
            self.anchor.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(out: &[Out]) -> Vec<String> {
        out.iter().filter_map(|o| if let Out::Send { msg, .. } = o { Some(msg.t().unwrap_or("").to_string()) } else { None }).collect()
    }

    /// A Mac on the right edge's middle half of a 1000×800 screen, pushed through at y = 400.
    fn crossed() -> Controller {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        assert!(c.peer_ready("mac", "Mac", "macos"));
        assert_eq!(c.layout.on(Edge::Right).map(|(id, _)| id), Some("mac"), "first device goes right");
        let mut out = vec![];
        for i in 0..10 {
            out = c.motion(999.0, 400.0, 20.0, 0.0, false, 1000 + i * 10);
            if out.contains(&Out::Grab) {
                break;
            }
            assert!(matches!(out[..], [Out::Glow { edge: Edge::Right, from: 200.0, to: 600.0, level }] if level > 0.0 && level < 1.0), "{out:?}");
        }
        assert!(matches!(out[0], Out::Glow { level: 0.0, .. }), "the glow goes out as it crosses");
        let out = &out[1..];
        assert_eq!(out[0], Out::Grab);
        assert_eq!(out[1], Out::Send { peer: "mac".into(), msg: json!({"t":"ctl_enter","edge":"left","rel":0.5}) });
        c
    }

    #[test]
    fn layout_shares_an_edge_and_round_trips() {
        let mut l = Layout::default();
        assert!(l.auto_assign("a", "A") && l.auto_assign("b", "B") && l.auto_assign("c", "C"));
        assert_eq!(l.on(Edge::Right).unwrap().0, "a");
        assert_eq!(l.on(Edge::Left).unwrap().0, "b");
        assert_eq!(l.map["c"].edge, None, "never top or bottom on its own");
        l.set("c", Some(Edge::Right), 0.0, 1.0, "C");
        let span = |l: &Layout, k: &str| (l.map[k].edge, (l.map[k].start * 100.0).round() as i32, (l.map[k].end * 100.0).round() as i32);
        assert_eq!((span(&l, "a"), span(&l, "c")), ((Some(Edge::Right), 0, 50), (Some(Edge::Right), 50, 100)), "half each");
        l.set("c", Some(Edge::Right), 0.3, 1.0, "C");
        assert_eq!((span(&l, "a").2, span(&l, "c").1), (30, 30), "the border moves");
        l.set("a", Some(Edge::Right), 0.7, 1.0, "A");
        assert_eq!((span(&l, "c").1, span(&l, "c").2, span(&l, "a").1, span(&l, "a").2), (0, 70, 70, 100), "they change places");
        l.set("a", Some(Edge::Top), 0.0, 0.5, "A");
        assert_eq!(span(&l, "c"), (Some(Edge::Right), 0, 100), "the next one takes the part that is left");
        assert_eq!(Layout::from_json(&l.to_json()), l);
        assert!(!l.auto_assign("c", "C"), "known and unchanged");
    }

    #[test]
    fn align_solo_less_than_one_preserves_size() {
        let mut l = Layout::default();
        l.set("a", Some(Edge::Right), 0.2, 0.6, "A");
        let span = |l: &Layout, k: &str| ((l.map[k].start * 100.0).round() as i32, (l.map[k].end * 100.0).round() as i32);
        l.align("a", EdgeAlign::Start);
        assert_eq!(span(&l, "a"), (0, 40));
        l.align("a", EdgeAlign::Middle);
        assert_eq!(span(&l, "a"), (30, 70));
        l.align("a", EdgeAlign::End);
        assert_eq!(span(&l, "a"), (60, 100));
    }

    #[test]
    fn align_solo_full_edge_shrinks_to_half() {
        let mut l = Layout::default();
        l.set("a", Some(Edge::Left), 0.0, 1.0, "A");
        let span = |l: &Layout, k: &str| ((l.map[k].start * 100.0).round() as i32, (l.map[k].end * 100.0).round() as i32);
        l.align("a", EdgeAlign::End);
        assert_eq!(span(&l, "a"), (50, 100));
        l.set("a", Some(Edge::Left), 0.0, 1.0, "A");
        l.align("a", EdgeAlign::Middle);
        assert_eq!(span(&l, "a"), (25, 75));
        l.set("a", Some(Edge::Left), 0.0, 1.0, "A");
        l.align("a", EdgeAlign::Start);
        assert_eq!(span(&l, "a"), (0, 50));
    }

    #[test]
    fn align_shared_edge_swaps_and_clamps() {
        let mut l = Layout::default();
        l.set("a", Some(Edge::Right), 0.0, 0.5, "A");
        l.set("b", Some(Edge::Right), 0.5, 1.0, "B");
        let span = |l: &Layout, k: &str| ((l.map[k].start * 100.0).round() as i32, (l.map[k].end * 100.0).round() as i32);
        assert_eq!((span(&l, "a"), span(&l, "b")), ((0, 50), (50, 100)));
        // Aligning A to End swaps A and B cleanly.
        l.align("a", EdgeAlign::End);
        assert_eq!((span(&l, "b"), span(&l, "a")), ((0, 50), (50, 100)));
        // With a gap before a neighbor, aligning clamps at the neighbor without overlapping.
        let mut g = Layout::default();
        g.map.insert("a".into(), Placement { edge: Some(Edge::Right), start: 0.0, end: 0.3, name: "A".into() });
        g.map.insert("b".into(), Placement { edge: Some(Edge::Right), start: 0.6, end: 1.0, name: "B".into() });
        g.align("a", EdgeAlign::Middle); // wants 0.35..0.65 -> clamps against b at 0.3..0.6
        assert_eq!((span(&g, "a"), span(&g, "b")), ((30, 60), (60, 100)));
    }

    #[test]
    fn a_push_crosses_but_brushing_the_edge_does_not() {
        let mut p = EdgePush::default();
        assert!(matches!(p.feed(0, 30.0, 100.0), Push::Charging(_)));
        assert!(matches!(p.feed(10, 30.0, 100.0), Push::Charging(_)));
        assert_eq!(p.feed(20, 50.0, 100.0), Push::Cross, "100 within half a second");
        let mut p = EdgePush::default();
        assert!(matches!(p.feed(0, 5.0, 100.0), Push::Charging(_)));
        assert_eq!(p.feed(10, -10.0, 100.0), Push::Reset, "moving back in starts over");
        let mut p = EdgePush::default();
        let mut t = 0;
        let mut r = Push::Reset;
        while t <= 600 && r != Push::Cross {
            r = p.feed(t, 2.0, 100.0);
            t += 20;
        }
        assert_eq!(r, Push::Cross, "a slow steady push crosses too");
        assert!(t > 300, "but not at once");
    }

    #[test]
    fn crossing_needs_an_online_device_in_the_span() {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        c.peer_ready("mac", "Mac", "macos");
        for i in 0..20 {
            assert!(c.motion(999.0, 100.0, 50.0, 0.0, false, i * 10).is_empty(), "above the span");
            assert!(c.motion(500.0, 400.0, 50.0, 0.0, false, i * 10).is_empty(), "not on an edge");
            assert!(c.motion(999.0, 400.0, 50.0, 0.0, true, i * 10).is_empty(), "dragging");
        }
        c.peer_gone("mac");
        for i in 0..20 {
            assert!(c.motion(999.0, 400.0, 50.0, 0.0, false, 1000 + i * 10).is_empty(), "offline");
        }
    }

    #[test]
    fn hand_off_moves_and_the_way_back() {
        let mut c = crossed();
        assert_eq!(c.on_message("mac", &json!({"t":"ctl_ack"}), 1100), vec![Out::Hide]);
        let out = c.moved(10.0, 3.0, 1200);
        assert_eq!(out, vec![Out::Send { peer: "mac".into(), msg: json!({"t":"ptr_move","dx":10.0,"dy":3.0}) }]);
        assert!(c.moved(5.0, 0.0, 1201).is_empty(), "coalesced");
        assert_eq!(sent(&c.tick(1210)), vec!["ptr_move"]);
        // Back left past the entry edge: home, with a leave.
        let out = c.moved(-220.0, 0.0, 1300);
        assert!(sent(&out).contains(&"ctl_leave".to_string()));
        assert!(out.iter().any(|o| matches!(o, Out::Release { x, y } if *x == 991.0 && (*y - 403.0).abs() < 0.01)));
        assert_eq!(c.capturing(), None);
        for i in 0..10 {
            assert!(c.motion(999.0, 400.0, 50.0, 0.0, false, 1310 + i * 10).is_empty(), "no bounce right after");
        }
    }

    #[test]
    fn no_ack_gives_the_cursor_back_and_waits() {
        let mut c = crossed();
        assert!(!c.tick(1700).iter().any(|o| matches!(o, Out::Release { .. })), "a slow moment on the Wi-Fi is not a no");
        let out = c.tick(2700);
        assert!(out.iter().any(|o| matches!(o, Out::Release { .. })));
        assert!(out.iter().any(|o| matches!(o, Out::Notice(_))));
        for i in 0..20 {
            assert!(c.motion(999.0, 400.0, 50.0, 0.0, false, 3000 + i * 10).is_empty(), "not again for 5 s");
        }
    }

    #[test]
    fn the_target_sends_it_back_at_its_point() {
        let mut c = crossed();
        c.on_message("mac", &json!({"t":"ctl_ack"}), 1100);
        let out = c.on_message("mac", &json!({"t":"ctl_leave","edge":"left","rel":0.0}), 1500);
        assert!(sent(&out).is_empty(), "no echo");
        assert!(out.contains(&Out::Release { x: 991.0, y: 200.0 }), "top of the span");
    }

    #[test]
    fn keys_buttons_scroll_and_recall() {
        let mut c = crossed();
        c.on_message("mac", &json!({"t":"ctl_ack"}), 1100);
        // Ctrl+C on Linux is ⌘C on the Mac.
        let a = c.key(29, true, 1200);
        let b = c.key(46, true, 1201);
        let hid = |o: &Out| if let Out::Send { msg, .. } = o { msg.get("hid").and_then(|h| h.as_u64()) } else { None };
        assert!(a.iter().chain(b.iter()).filter_map(hid).any(|h| h == 0xE3), "Ctrl became ⌘: {a:?} {b:?}");
        assert_eq!(c.button(0, true).len(), 1);
        assert!(c.button(0, true).is_empty(), "already down");
        assert!(c.moved(-100.0, 0.0, 1300).iter().all(|o| !matches!(o, Out::Release { .. })), "a held button never comes home");
        c.button(0, false);
        assert_eq!(sent(&c.scroll(0.0, 1.0, false)), vec!["ptr_scroll"]);
        c.key(46, false, 1302);
        c.key(29, false, 1303);
        for t in [1400, 1500] {
            c.key(1, true, t);
            c.key(1, false, t + 1);
        }
        let out = c.key(1, true, 1600);
        assert!(sent(&out).contains(&"ctl_leave".to_string()), "three Escs");
    }

    #[test]
    fn being_controlled_stops_and_blocks_capture() {
        let mut c = crossed();
        assert!(sent(&c.set_controlled(true)).contains(&"ctl_leave".to_string()));
        for i in 0..20 {
            assert!(c.motion(999.0, 400.0, 50.0, 0.0, false, 5000 + i * 10).is_empty());
        }
    }

    #[test]
    fn a_phone_gets_the_typed_character() {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        c.peer_ready("p", "Pixel", "android");
        for i in 0..10 {
            if c.motion(999.0, 400.0, 30.0, 0.0, false, i * 10).contains(&Out::Grab) {
                break;
            }
        }
        c.on_message("p", &json!({"t":"ctl_ack"}), 200);
        c.key(42, true, 300); // Shift
        let out = c.key(30, true, 301); // A
        assert!(matches!(&out[0], Out::Send { msg, .. } if msg["text"] == "A"));
    }

    #[test]
    fn the_glow_fades_and_live_edges_follow_who_is_online() {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        c.peer_ready("mac", "Mac", "macos");
        assert_eq!(c.live_edges(), vec![(Edge::Right, 0.25, 0.75)]);
        assert!(matches!(c.motion(999.0, 400.0, 20.0, 0.0, false, 0)[..], [Out::Glow { .. }]));
        assert!(c.tick(200).is_empty(), "still charged");
        assert!(matches!(c.tick(700)[..], [Out::Glow { level: 0.0, .. }]), "faded");
        assert!(c.tick(800).is_empty(), "off once");
        c.peer_gone("mac");
        assert!(c.live_edges().is_empty());
    }

    fn carry_files() -> Vec<CarryFile> {
        vec![
            CarryFile { path: "/home/me/a.jpg".into(), name: "a.jpg".into(), kind: "image".into(), size: 1000 },
            CarryFile { path: "/home/me/b.txt".into(), name: "b.txt".into(), kind: "file".into(), size: 20 },
        ]
    }

    #[test]
    fn dragged_files_are_carried_across_and_dropped() {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        c.peer_ready("mac", "Mac", "macos");
        // A drag without the device taking drops: no strip, no crossing.
        assert!(c.motion(999.0, 400.0, 50.0, 0.0, true, 0).is_empty());
        c.peer_takes_drops("mac", true);
        let out = c.motion(999.0, 400.0, 10.0, 0.0, true, 10);
        assert_eq!(out, vec![Out::Strip(Some((Edge::Right, 200.0, 600.0)))], "the strip comes up, nothing charges without files");
        c.drag_files(carry_files());
        let mut out = vec![];
        for i in 0..10 {
            out = c.motion(999.0, 400.0, 30.0, 0.0, true, 100 + i * 10);
            if out.contains(&Out::Carry) {
                break;
            }
        }
        assert!(out.contains(&Out::Carry) && !out.contains(&Out::Grab), "carrying keeps the pointer on the strip: {out:?}");
        let msgs: Vec<Value> = out.iter().filter_map(|o| if let Out::Send { msg, .. } = o { Some(msg.clone()) } else { None }).collect();
        assert_eq!(msgs[0]["t"], "ctl_enter");
        assert_eq!(msgs[1], json!({"t":"drag_carry","id":1,"names":["a.jpg","b.txt"],"kinds":["image","file"],"count":2,"totalBytes":1020}));
        let out = c.dropped(vec!["/home/me/a.jpg".into(), "/home/me/b.txt".into()]);
        assert!(sent(&out).contains(&"drag_drop".to_string()));
        assert!(out.contains(&Out::SendFiles { peer: "mac".into(), name: "Mac".into(), paths: vec!["/home/me/a.jpg".into(), "/home/me/b.txt".into()] }));
        assert!(out.contains(&Out::Grab) && out.contains(&Out::Strip(None)), "then controlling goes on as usual");
        assert_eq!(c.capturing(), Some("mac"));
    }

    #[test]
    fn coming_back_while_carrying_cancels_and_the_drag_goes_on() {
        let mut c = Controller::new(Layout::default(), (1000.0, 800.0));
        c.peer_ready("mac", "Mac", "macos");
        c.peer_takes_drops("mac", true);
        c.motion(999.0, 400.0, 1.0, 0.0, true, 0);
        c.drag_files(carry_files());
        for i in 0..10 {
            if c.motion(999.0, 400.0, 30.0, 0.0, true, 100 + i * 10).contains(&Out::Carry) {
                break;
            }
        }
        let out = c.moved(-220.0, 0.0, 400);
        assert_eq!(sent(&out)[..], ["ptr_move".to_string(), "drag_cancel".to_string(), "ctl_leave".to_string()][..], "the last move, then the cancel");
        assert!(out.iter().any(|o| matches!(o, Out::Release { .. })) && out.contains(&Out::Strip(None)));
        // Released without a drop: the strip goes, the files are forgotten.
        let out = c.motion(500.0, 400.0, 0.0, 0.0, false, 2000);
        assert!(out.is_empty());
        assert!(c.dropped(vec![]).is_empty());
    }

    /// The ring: this computer, a Mac on the right, a phone on the left, and the phone on the Mac's right.
    fn ring() -> Controller {
        let mut c = crossed();
        c.peer_ready("phone", "Pixel", "android");
        assert_eq!(c.layout.on(Edge::Left).map(|(id, _)| id), Some("phone"));
        c.on_message("mac", &json!({"t":"ctl_ack"}), 1100);
        c
    }

    fn enter(out: &[Out]) -> Value {
        out.iter().find_map(|o| if let Out::Send { peer, msg } = o { (msg.t() == Some("ctl_enter")).then(|| { let mut m = msg.clone(); m["peer"] = json!(peer); m }) } else { None }).expect("a ctl_enter")
    }

    #[test]
    fn goes_on_round_the_ring_and_comes_home_on_the_other_side() {
        let mut c = ring();
        let out = c.on_message("mac", &json!({"t":"ctl_leave","edge":"right","to":"phone","rel":0.25}), 2000);
        assert_eq!(enter(&out), json!({"t":"ctl_enter","edge":"left","rel":0.25,"from":"mac","peer":"phone"}));
        assert!(out.contains(&Out::Status(Some("Pixel".into()))) && !out.iter().any(|o| matches!(o, Out::Release { .. })), "never home in between");
        assert_eq!(c.capturing(), Some("phone"));
        c.on_message("phone", &json!({"t":"ctl_ack"}), 2050);
        assert_eq!(sent(&c.moved(5.0, 0.0, 2100)), vec!["ptr_move"]);
        // Out by the phone's right edge: this computer has the phone on its left.
        let out = c.on_message("phone", &json!({"t":"ctl_leave","edge":"right","home":true,"across":0.5}), 3000);
        assert!(out.contains(&Out::Release { x: 8.0, y: 400.0 }), "on the left side, where the phone is: {out:?}");
        assert_eq!(c.capturing(), None);
        for i in 0..5 {
            assert!(c.motion(0.0, 400.0, -50.0, 0.0, false, 3100 + i * 10).is_empty(), "no bounce straight back");
        }
    }

    #[test]
    fn steps_back_the_way_it_came() {
        let mut c = ring();
        c.on_message("mac", &json!({"t":"ctl_leave","edge":"right","to":"phone","rel":0.25}), 2000);
        c.on_message("phone", &json!({"t":"ctl_ack"}), 2050);
        assert!(c.moved(-400.0, 0.0, 2100).iter().all(|o| !matches!(o, Out::Release { .. })), "the phone says when it leaves");
        let out = c.on_message("phone", &json!({"t":"ctl_leave","edge":"left","rel":0.3}), 2500);
        assert_eq!(enter(&out), json!({"t":"ctl_enter","edge":"right","rel":0.3,"from":"phone","peer":"mac"}));
        c.on_message("mac", &json!({"t":"ctl_ack"}), 2550);
        let out = c.on_message("mac", &json!({"t":"ctl_leave","edge":"left","home":true,"rel":0.0}), 3000);
        assert!(out.contains(&Out::Release { x: 991.0, y: 200.0 }), "{out:?}");
    }

    #[test]
    fn stays_when_the_next_device_is_not_there() {
        let mut c = ring();
        let out = c.on_message("mac", &json!({"t":"ctl_leave","edge":"top","to":"nobody","rel":0.5}), 2000);
        assert_eq!(enter(&out), json!({"t":"ctl_enter","edge":"top","rel":0.5,"again":true,"peer":"mac"}));
        assert_eq!(c.capturing(), Some("mac"));
        // The phone goes away while the pointer is on it: home.
        c.on_message("mac", &json!({"t":"ctl_ack"}), 2050);
        c.on_message("mac", &json!({"t":"ctl_leave","edge":"right","to":"phone","rel":0.5}), 2100);
        assert!(c.peer_gone("phone").iter().any(|o| matches!(o, Out::Release { .. })));
    }
}
