//! Screen-edge geometry for controlling another device through an edge, shared by the X11 and Wayland watchers. Pure.
//!
//! - [`barriers`]: the lines on the outer edges of the displays where the Wayland InputCapture portal should catch the
//!   pointer (only where a device sits, so the rest of every edge behaves as always).
//! - [`Charge`]: on Wayland the portal has already caught the pointer when it touches such a line; the push through
//!   the edge is measured from there, and a push that turns back or stops hands the pointer straight back.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub fn vertical(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
    /// How much of a motion goes out through this side.
    pub fn outward(self, dx: f64, dy: f64) -> f64 {
        match self {
            Side::Left => -dx,
            Side::Right => dx,
            Side::Top => -dy,
            Side::Bottom => dy,
        }
    }
}

/// A display: x, y, width, height (the portal's zones, in the desktop's logical pixels).
pub type Zone = (i32, i32, u32, u32);

/// A barrier line: x1, y1, x2, y2.
pub type Line = (i32, i32, i32, i32);

/// The bounding box of all displays: x, y, width, height.
pub fn union(zones: &[Zone]) -> Option<(i32, i32, i32, i32)> {
    let x0 = zones.iter().map(|z| z.0).min()?;
    let y0 = zones.iter().map(|z| z.1).min()?;
    let x1 = zones.iter().map(|z| z.0 + z.2 as i32).max()?;
    let y1 = zones.iter().map(|z| z.1 + z.3 as i32).max()?;
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// True when `zones[idx]` has no neighbouring zone touching its `side` edge, so that edge faces open space.
fn is_exposed(zones: &[Zone], idx: usize, side: Side) -> bool {
    let (x, y, w, h) = zones[idx];
    let (w, h) = (w as i32, h as i32);
    !zones.iter().enumerate().any(|(j, &(ox, oy, ow, oh))| {
        if j == idx {
            return false;
        }
        let (ow, oh) = (ow as i32, oh as i32);
        match side {
            Side::Left => ox + ow == x && oy < y + h && oy + oh > y,
            Side::Right => ox == x + w && oy < y + h && oy + oh > y,
            Side::Top => oy + oh == y && ox < x + w && ox + ow > x,
            Side::Bottom => oy == y + h && ox < x + w && ox + ow > x,
        }
    })
}

/// The portal's barrier lines (x1, y1, x2, y2) for devices on `edges` (side, start, end as fractions of the whole
/// desktop's edge): on each display whose `side` edge faces open space, over the part inside the span. A barrier sits on
/// the zone's edge (the right edge is at x + width, as the portal expects).
pub fn barriers(zones: &[Zone], edges: &[(Side, f64, f64)]) -> Vec<(Side, Line)> {
    let Some((ux, uy, uw, uh)) = union(zones) else { return vec![] };
    let mut out = Vec::new();
    for &(side, a, b) in edges {
        let (lo, len) = if side.vertical() { (uy, uh) } else { (ux, uw) };
        let (s0, s1) = (lo + (a.clamp(0.0, 1.0) * len as f64).round() as i32, lo + (b.clamp(0.0, 1.0) * len as f64).round() as i32);
        for (idx, &(x, y, w, h)) in zones.iter().enumerate() {
            let (w, h) = (w as i32, h as i32);
            if !is_exposed(zones, idx, side) {
                continue;
            }
            let (z0, z1) = if side.vertical() { (y, y + h - 1) } else { (x, x + w - 1) };
            let (p, q) = (z0.max(s0), z1.min(s1 - 1));
            if p >= q {
                continue;
            }
            out.push((
                side,
                match side {
                    Side::Left => (x, p, x, q),
                    Side::Right => (x + w, p, x + w, q),
                    Side::Top => (p, y, q, y),
                    Side::Bottom => (p, y + h, q, y + h),
                },
            ));
        }
    }
    out
}

/// Same as [`widen`], using exclusive end coordinates (`y + h` / `x + w`) for portal backends that expect them.
pub fn widen_exclusive(zones: &[Zone], side: Side, line: Line) -> Option<Line> {
    let (x1, y1, _, _) = line;
    zones.iter().find_map(|&(x, y, w, h)| {
        let (w, h) = (w as i32, h as i32);
        let on = match side {
            Side::Left => x1 == x && (y..y + h).contains(&y1),
            Side::Right => x1 == x + w && (y..y + h).contains(&y1),
            Side::Top => y1 == y && (x..x + w).contains(&x1),
            Side::Bottom => y1 == y + h && (x..x + w).contains(&x1),
        };
        on.then(|| match side {
            Side::Left | Side::Right => (x1, y, x1, y + h),
            Side::Top | Side::Bottom => (x, y1, x + w, y1),
        })
    })
}

/// The whole edge of the display that `line` (one of [`barriers`]) sits on: KDE refuses a barrier that doesn't fill
/// a display's edge (xdg-desktop-portal-kde, checkAndMakeBarrier), so where it refuses one, the whole edge catches the
/// pointer and the watcher hands it straight back outside the device's part. None: on no display's edge.
pub fn widen(zones: &[Zone], side: Side, line: Line) -> Option<Line> {
    let (x1, y1, _, _) = line;
    zones.iter().find_map(|&(x, y, w, h)| {
        let (w, h) = (w as i32, h as i32);
        let on = match side {
            Side::Left => x1 == x && (y..y + h).contains(&y1),
            Side::Right => x1 == x + w && (y..y + h).contains(&y1),
            Side::Top => y1 == y && (x..x + w).contains(&x1),
            Side::Bottom => y1 == y + h && (x..x + w).contains(&x1),
        };
        on.then(|| match side {
            Side::Left | Side::Right => (x1, y, x1, y + h - 1),
            Side::Top | Side::Bottom => (x, y1, x + w - 1, y1),
        })
    })
}

/// Where along its side a line starts and ends (y for left and right, x for top and bottom), inclusive.
pub fn span(side: Side, (x1, y1, x2, y2): Line) -> (i32, i32) {
    if side.vertical() {
        (y1.min(y2), y1.max(y2))
    } else {
        (x1.min(x2), x1.max(x2))
    }
}

/// x, y, width, height.
pub type Rect = (i32, i32, u32, u32);

/// The glow on an edge while a push charges: the bar along the device's part of `side` (`from..to` pixels along it)
/// as x, y, width, height on a `screen`-sized desktop, and the bright part inside the bar (bar-local), filled from the
/// middle out to `level`.
pub fn glow_rects(side: Side, from: f64, to: f64, level: f64, screen: (f64, f64), thick: f64) -> (Rect, Rect) {
    let (from, to) = (from.max(0.0), to.max(from + 1.0));
    let len = to - from;
    let fill = (len * level.clamp(0.0, 1.0)).max(1.0);
    let off = ((len - fill) / 2.0).round() as i32;
    let (t, l, f) = (thick as u32, len.round() as u32, fill.round() as u32);
    match side {
        Side::Left => ((0, from as i32, t, l), (0, off, t, f)),
        Side::Right => (((screen.0 - thick) as i32, from as i32, t, l), (0, off, t, f)),
        Side::Top => ((from as i32, 0, l, t), (off, 0, f, t)),
        Side::Bottom => ((from as i32, (screen.1 - thick) as i32, l, t), (off, 0, f, t)),
    }
}

/// What to do with a pointer the portal caught on a barrier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Still pushing (or not yet decided).
    Keep,
    /// Not a push through: give the pointer back here.
    Release(f64, f64),
}

/// A pointer caught on `side` at `at`, while the push is measured (milliseconds).
#[derive(Debug, Clone)]
pub struct Charge {
    pub side: Side,
    pub at: (f64, f64),
    sideways: f64,
    inward: f64,
    last: u64,
    since: u64,
}

impl Charge {
    /// Inward motion that means "not going over there".
    pub const BACK: f64 = 6.0;
    /// A pause this long ends the push.
    pub const QUIET_MS: u64 = 500;
    /// Pushing that never crosses gives the pointer back after this long.
    pub const MAX_MS: u64 = 1500;
    /// Sliding this far along the edge (out of the device's part, or just moving on) gives it back.
    pub const SIDEWAYS: f64 = 60.0;

    pub fn new(side: Side, at: (f64, f64), now: u64) -> Charge {
        Charge { side, at, sideways: 0.0, inward: 0.0, last: now, since: now }
    }

    /// Where the pointer is, kept on the edge.
    pub fn position(&self) -> (f64, f64) {
        if self.side.vertical() {
            (self.at.0, self.at.1 + self.sideways)
        } else {
            (self.at.0 + self.sideways, self.at.1)
        }
    }

    fn back_here(&self) -> Step {
        let (x, y) = self.position();
        let i = self.inward.max(2.0);
        match self.side {
            Side::Left => Step::Release(x + i, y),
            Side::Right => Step::Release(x - i, y),
            Side::Top => Step::Release(x, y + i),
            Side::Bottom => Step::Release(x, y - i),
        }
    }

    pub fn motion(&mut self, dx: f64, dy: f64, now: u64) -> Step {
        self.last = now;
        let out = self.side.outward(dx, dy);
        if out < 0.0 {
            self.inward += -out;
        }
        self.sideways += if self.side.vertical() { dy } else { dx };
        if self.inward > Self::BACK || self.sideways.abs() > Self::SIDEWAYS {
            return self.back_here();
        }
        Step::Keep
    }

    pub fn tick(&self, now: u64) -> Step {
        if now.saturating_sub(self.last) > Self::QUIET_MS || now.saturating_sub(self.since) > Self::MAX_MS {
            return self.back_here();
        }
        Step::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barriers_follow_the_outer_edges_and_the_span() {
        let one = [(0, 0, 1920, 1080)];
        assert_eq!(barriers(&one, &[(Side::Right, 0.25, 0.75)]), vec![(Side::Right, (1920, 270, 1920, 809))]);
        assert_eq!(barriers(&one, &[(Side::Top, 0.0, 1.0)]), vec![(Side::Top, (0, 0, 1919, 0))]);
        // Two displays side by side: the right edge is the second one's, the top runs across both.
        let two = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(barriers(&two, &[(Side::Right, 0.0, 1.0)]), vec![(Side::Right, (3200, 0, 3200, 1023))]);
        assert_eq!(barriers(&two, &[(Side::Top, 0.0, 1.0)]).len(), 2);
        assert_eq!(barriers(&two, &[(Side::Left, 0.0, 1.0)]), vec![(Side::Left, (0, 0, 0, 1079))]);
        // Two displays of different heights: both bottom edges face open space, so both get barriers.
        assert_eq!(barriers(&two, &[(Side::Bottom, 0.0, 1.0)]), vec![(Side::Bottom, (0, 1080, 1919, 1080)), (Side::Bottom, (1920, 1024, 3199, 1024))]);
        assert_eq!(widen_exclusive(&two, Side::Right, (3200, 270, 3200, 809)), Some((3200, 0, 3200, 1024)));
        assert!(barriers(&[], &[(Side::Left, 0.0, 1.0)]).is_empty());
    }

    #[test]
    fn a_refused_barrier_widens_to_its_whole_display_edge() {
        let two = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        let part = barriers(&two, &[(Side::Right, 0.25, 0.75)]);
        assert_eq!(part, vec![(Side::Right, (3200, 270, 3200, 809))]);
        assert_eq!(widen(&two, Side::Right, part[0].1), Some((3200, 0, 3200, 1023)));
        assert_eq!(span(Side::Right, part[0].1), (270, 809));
        let left = barriers(&two, &[(Side::Left, 0.1, 0.2)]);
        assert_eq!(widen(&two, Side::Left, left[0].1), Some((0, 0, 0, 1079)));
        let top = barriers(&two, &[(Side::Top, 0.6, 0.7)]);
        assert_eq!(widen(&two, Side::Top, top[0].1), Some((1920, 0, 3199, 0)));
        let bottom = barriers(&two, &[(Side::Bottom, 0.0, 0.3)]);
        assert_eq!(widen(&two, Side::Bottom, bottom[0].1), Some((0, 1080, 1919, 1080)));
        assert_eq!(widen(&two, Side::Left, (5, 0, 5, 10)), None);
    }

    #[test]
    fn the_glow_sits_on_the_edge_and_fills_from_the_middle() {
        let (bar, fill) = glow_rects(Side::Right, 270.0, 810.0, 0.5, (1920.0, 1080.0), 6.0);
        assert_eq!(bar, (1914, 270, 6, 540));
        assert_eq!(fill, (0, 135, 6, 270));
        let (bar, fill) = glow_rects(Side::Top, 0.0, 1920.0, 1.0, (1920.0, 1080.0), 6.0);
        assert_eq!((bar, fill), ((0, 0, 1920, 6), (0, 0, 1920, 6)));
        assert_eq!(glow_rects(Side::Bottom, 0.0, 100.0, 0.1, (1920.0, 1080.0), 6.0).0 .1, 1074);
    }

    #[test]
    fn a_caught_pointer_comes_back_unless_it_keeps_pushing() {
        let mut c = Charge::new(Side::Right, (1919.0, 500.0), 0);
        assert_eq!(c.motion(10.0, 1.0, 10), Step::Keep);
        assert_eq!(c.position(), (1919.0, 501.0), "kept on the edge");
        assert_eq!(c.motion(-8.0, 0.0, 20), Step::Release(1911.0, 501.0), "turned back");
        let c = Charge::new(Side::Left, (0.0, 300.0), 0);
        assert_eq!(c.tick(400), Step::Keep);
        assert_eq!(c.tick(600), Step::Release(2.0, 300.0), "stopped pushing");
        let mut c = Charge::new(Side::Bottom, (100.0, 1079.0), 0);
        assert!(matches!(c.motion(80.0, 1.0, 10), Step::Release(..)), "slid along the edge");
    }
}
