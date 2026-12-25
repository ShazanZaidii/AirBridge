//! This computer's own mouse and keyboard for controlling another device through a screen edge (X11).
//!
//! - Watching: the mouse's motion (XInput2 raw events, so a push against an edge counts even though the pointer can't
//!   move any further) with the pointer's position and whether a button is held.
//! - Controlling: the pointer and keyboard are grabbed, the cursor hidden; motion comes from the pointer kept in the
//!   middle of the screen (so the desktop's acceleration applies), keys come as Linux key codes from the physical key.
//! - Giving back: the grabs end and the cursor appears where the controller says.
//!
//! Wayland compositors keep the pointer to themselves; there the InputCapture portal does the same
//! (`capture_portal`), and this module's [`EdgeWatch`] is the one handle for both.

use std::sync::mpsc;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode, GrabStatus, KeyButMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    /// Watching: the pointer is at `(x, y)` after the mouse moved `(dx, dy)`; `button` = a button is held.
    Motion { x: f64, y: f64, dx: f64, dy: f64, button: bool, alt: bool },
    /// Controlling: the mouse moved this many pixels.
    Moved { dx: f64, dy: f64 },
    /// Controlling: 0 left, 1 right, 2 middle.
    Button { b: u8, down: bool },
    /// Controlling: content motion (+dy = content up = wheel down), in notches or (`px`) pixels.
    Scroll { dx: f64, dy: f64, px: bool },
    /// The desktop's size is known or changed (Wayland learns it from the portal).
    Screen { w: f64, h: f64 },
    /// Controlling: a Linux key code.
    Key { code: u16, down: bool },
    /// Watching: a mouse button went down.
    Click,
    /// The grab couldn't be taken (a menu holds the pointer): give control back.
    Lost,
    /// §8.8: a drag of these files is over the drop strip (empty: it left).
    DragFiles(Vec<crate::xdnd::DragFile>),
    /// §8.8: the carried files were dropped on the strip.
    Dropped(Vec<String>),
    /// Wayland InputCapture status: `None` = active, `Some(msg)` = couldn't start or was denied.
    PortalStatus(Option<String>),
}

pub(crate) enum Cmd {
    Grab,
    Release { x: f64, y: f64 },
    /// §8.6 "Any keyboard": take the keyboard only (its keys come as [`Ev::Key`]), or give it back.
    Keyboard(bool),
    /// Where devices sit: side, start, end (fractions of the whole edge). Wayland catches the pointer only there.
    Edges(Vec<(crate::edges::Side, f64, f64)>),
    /// Ask the Wayland InputCapture portal to start again (e.g. after allowing it or clicking Try again).
    RetryPortal,
    /// §8.8: the drop strip on this part of an edge (pixels along it), or none.
    Strip(Option<(crate::edges::Side, f64, f64)>),
    /// §8.8: carrying: hold the pointer where it is (on the strip) and send the mouse's motion.
    Carry,
}

pub struct EdgeWatch {
    tx: Box<dyn Fn(Cmd) + Send + Sync>,
    /// The desktop in pixels; (0, 0) until known (then [`Ev::Screen`] says).
    pub screen: (f64, f64),
}

impl EdgeWatch {
    pub(crate) fn new(tx: Box<dyn Fn(Cmd) + Send + Sync>) -> EdgeWatch {
        EdgeWatch { tx, screen: (0.0, 0.0) }
    }

    /// Starts watching; `on` gets every event on the watcher's thread. X11 (XInput2), or the InputCapture portal on
    /// Wayland.
    pub fn start(mut on: impl FnMut(Ev) + Send + 'static) -> Result<EdgeWatch, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            #[cfg(target_os = "linux")]
            return crate::capture_portal::start(on);
            #[cfg(not(target_os = "linux"))]
            return Err("Wayland".into());
        }
        let (conn, n) = x11rb::connect(None).map_err(|e| format!("no X display: {e}"))?;
        let s = &conn.setup().roots[n];
        let (root, screen) = (s.root, (s.width_in_pixels as f64, s.height_in_pixels as f64));
        let v = conn.xinput_xi_query_version(2, 2).map_err(|e| e.to_string())?.reply().map_err(|e| format!("no XInput2: {e}"))?;
        if v.major_version < 2 {
            return Err("no XInput2".into());
        }
        conn.xinput_xi_select_events(root, &[xinput::EventMask { deviceid: 1, mask: vec![xinput::XIEventMask::RAW_MOTION | xinput::XIEventMask::RAW_BUTTON_PRESS] }])
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())?;
        let hidden = invisible_cursor(&conn, root).unwrap_or(0);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("edge-watch".into())
            .spawn(move || run(conn, root, screen, hidden, rx, &mut on))
            .map_err(|e| e.to_string())?;
        Ok(EdgeWatch {
            tx: Box::new(move |c| {
                let _ = tx.send(c);
            }),
            screen,
        })
    }

    /// Take the pointer and keyboard and hide the cursor.
    pub fn grab(&self) {
        (self.tx)(Cmd::Grab)
    }

    /// Give them back with the cursor at `(x, y)`.
    pub fn release(&self, x: f64, y: f64) {
        (self.tx)(Cmd::Release { x, y })
    }

    /// §8.8: show the drop strip there (X11), or hide it.
    pub fn strip(&self, at: Option<(crate::edges::Side, f64, f64)>) {
        (self.tx)(Cmd::Strip(at))
    }

    /// §8.8: carry the dragged files across.
    pub fn carry(&self) {
        (self.tx)(Cmd::Carry)
    }

    /// Take only the keyboard, or give it back (X11).
    pub fn keyboard(&self, take: bool) {
        (self.tx)(Cmd::Keyboard(take))
    }

    /// The parts of the edges where devices sit (Wayland asks the desktop to catch the pointer there).
    pub fn set_edges(&self, edges: Vec<(crate::edges::Side, f64, f64)>) {
        (self.tx)(Cmd::Edges(edges))
    }

    /// Retry starting the Wayland InputCapture session.
    pub fn retry_portal(&self) {
        (self.tx)(Cmd::RetryPortal)
    }
}

/// A 1×1 cursor with nothing drawn (a grab's cursor; X has no "hide" without XFixes).
fn invisible_cursor(conn: &RustConnection, root: u32) -> Option<u32> {
    let pixmap = conn.generate_id().ok()?;
    conn.create_pixmap(1, pixmap, root, 1, 1).ok()?;
    let cursor = conn.generate_id().ok()?;
    conn.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0).ok()?;
    conn.free_pixmap(pixmap).ok()?;
    conn.flush().ok()?;
    Some(cursor)
}

fn fp(v: &xinput::Fp3232) -> f64 {
    v.integral as f64 + v.frac as f64 / 4_294_967_296.0
}

/// X and Y of a raw motion (valuators 0 and 1), as the desktop moves the pointer (with acceleration).
fn raw_delta(e: &xinput::RawMotionEvent) -> (f64, f64) {
    let (mut dx, mut dy, mut i) = (0.0, 0.0, 0usize);
    for bit in 0..e.valuator_mask.len() * 32 {
        if e.valuator_mask[bit / 32] & (1 << (bit % 32)) == 0 {
            continue;
        }
        match bit {
            0 => dx = e.axisvalues.get(i).map(fp).unwrap_or(0.0),
            1 => dy = e.axisvalues.get(i).map(fp).unwrap_or(0.0),
            _ => {}
        }
        i += 1;
    }
    (dx, dy)
}

fn run(conn: RustConnection, root: u32, screen: (f64, f64), hidden: u32, rx: mpsc::Receiver<Cmd>, on: &mut dyn FnMut(Ev)) {
    let centre = ((screen.0 / 2.0) as i16, (screen.1 / 2.0) as i16);
    let mut grabbed = false;
    // Only the keyboard is taken (it types on another device); the mouse stays this computer's.
    let mut lent = false;
    // After a warp to the middle, motion from before it is stale until the warp's own event arrives.
    let mut settling = false;
    let mut last = centre;
    // §8.8: the drop strip, and where the pointer is held while carrying dragged files.
    let mut strip = crate::xdnd::Strip::new(&conn, root);
    let mut carrying: Option<(i16, i16)> = None;
    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Grab if !grabbed => {
                    let mask = EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
                    // Right after a carried drop the file manager may still hold the pointer for a moment.
                    let mut p = None;
                    for _ in 0..12 {
                        p = conn.grab_pointer(false, root, mask, GrabMode::ASYNC, GrabMode::ASYNC, 0u32, hidden, x11rb::CURRENT_TIME).ok().and_then(|c| c.reply().ok());
                        if p.as_ref().map(|r| r.status) != Some(GrabStatus::ALREADY_GRABBED) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    let k = conn.grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC).ok().and_then(|c| c.reply().ok());
                    carrying = None;
                    if p.map(|r| r.status) != Some(GrabStatus::SUCCESS) || k.map(|r| r.status) != Some(GrabStatus::SUCCESS) {
                        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                        let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                        let _ = conn.flush();
                        on(Ev::Lost);
                        continue;
                    }
                    grabbed = true;
                    let _ = conn.warp_pointer(0u32, root, 0, 0, 0, 0, centre.0, centre.1);
                    let _ = conn.flush();
                    settling = true;
                    last = centre;
                }
                Cmd::Strip(at) => {
                    if let Some(st) = strip.as_mut() {
                        match at {
                            Some((side, a, b)) => st.show(&conn, side, a, b, screen),
                            None => st.hide(&conn),
                        }
                    }
                }
                Cmd::Carry => {
                    // The file manager holds the pointer for its drag: keep it on the strip, read the raw motion.
                    carrying = conn.query_pointer(root).ok().and_then(|c| c.reply().ok()).map(|q| (q.root_x, q.root_y));
                    if let Some(st) = strip.as_mut() {
                        st.accept = true;
                    }
                }
                Cmd::Release { x, y } => {
                    carrying = None;
                    if let Some(st) = strip.as_mut() {
                        st.accept = false;
                    }
                    let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                    let _ = conn.warp_pointer(0u32, root, 0, 0, 0, 0, x as i16, y as i16);
                    let _ = conn.flush();
                    grabbed = false;
                }
                Cmd::Keyboard(take) => {
                    if take && !grabbed && !lent {
                        lent = conn.grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC).ok().and_then(|c| c.reply().ok()).map(|r| r.status) == Some(GrabStatus::SUCCESS);
                    } else if !take && lent {
                        if !grabbed {
                            let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                            let _ = conn.flush();
                        }
                        lent = false;
                    }
                }
                Cmd::Grab | Cmd::Edges(_) | Cmd::RetryPortal => {}
            }
        }
        // Drain what's waiting; raw motion is summed into one watching step.
        let (mut rdx, mut rdy, mut raw) = (0.0, 0.0, false);
        let mut any = false;
        loop {
            match conn.poll_for_event() {
                Ok(Some(ev)) => {
                    any = true;
                    match ev {
                        Event::XinputRawMotion(e) if carrying.is_some() => {
                            let (dx, dy) = raw_delta(&e);
                            on(Ev::Moved { dx, dy });
                            let (ax, ay) = carrying.unwrap_or_default();
                            let _ = conn.warp_pointer(0u32, root, 0, 0, 0, 0, ax, ay);
                            let _ = conn.flush();
                        }
                        Event::ClientMessage(e) => match strip.as_mut().and_then(|st| st.client_message(&conn, &e)) {
                            Some(crate::xdnd::DndEvent::Files(f)) => on(Ev::DragFiles(f)),
                            Some(crate::xdnd::DndEvent::Dropped(p)) => {
                                carrying = None;
                                on(Ev::Dropped(p));
                            }
                            None => {}
                        },
                        Event::SelectionNotify(e) => {
                            if let Some(crate::xdnd::DndEvent::Files(f)) = strip.as_mut().and_then(|st| st.selection_notify(&conn, &e)) {
                                on(Ev::DragFiles(f));
                            }
                        }
                        Event::XinputRawButtonPress(_) if !grabbed && lent => on(Ev::Click),
                        Event::XinputRawMotion(e) if !grabbed => {
                            let (dx, dy) = raw_delta(&e);
                            rdx += dx;
                            rdy += dy;
                            raw = true;
                        }
                        Event::MotionNotify(e) if grabbed => {
                            let p = (e.root_x, e.root_y);
                            if settling {
                                if p == centre {
                                    settling = false;
                                    last = centre;
                                }
                                continue;
                            }
                            let (dx, dy) = ((p.0 - last.0) as f64, (p.1 - last.1) as f64);
                            last = p;
                            if dx != 0.0 || dy != 0.0 {
                                on(Ev::Moved { dx, dy });
                            }
                            // Keep room to move in every direction.
                            if (p.0 - centre.0).abs() > centre.0 / 2 || (p.1 - centre.1).abs() > centre.1 / 2 {
                                let _ = conn.warp_pointer(0u32, root, 0, 0, 0, 0, centre.0, centre.1);
                                let _ = conn.flush();
                                settling = true;
                            }
                        }
                        Event::ButtonPress(e) if grabbed => match e.detail {
                            1 => on(Ev::Button { b: 0, down: true }),
                            2 => on(Ev::Button { b: 2, down: true }),
                            3 => on(Ev::Button { b: 1, down: true }),
                            4 => on(Ev::Scroll { dx: 0.0, dy: -1.0, px: false }),
                            5 => on(Ev::Scroll { dx: 0.0, dy: 1.0, px: false }),
                            6 => on(Ev::Scroll { dx: -1.0, dy: 0.0, px: false }),
                            7 => on(Ev::Scroll { dx: 1.0, dy: 0.0, px: false }),
                            _ => {}
                        },
                        Event::ButtonRelease(e) if grabbed => match e.detail {
                            1 => on(Ev::Button { b: 0, down: false }),
                            2 => on(Ev::Button { b: 2, down: false }),
                            3 => on(Ev::Button { b: 1, down: false }),
                            _ => {}
                        },
                        // X key codes are Linux key codes + 8.
                        Event::KeyPress(e) if grabbed || lent => on(Ev::Key { code: (e.detail as u16).saturating_sub(8), down: true }),
                        Event::KeyRelease(e) if grabbed || lent => on(Ev::Key { code: (e.detail as u16).saturating_sub(8), down: false }),
                        _ => {}
                    }
                }
                Ok(None) => break,
                Err(_) => return,
            }
        }
        if raw && !grabbed {
            if let Some(q) = conn.query_pointer(root).ok().and_then(|c| c.reply().ok()) {
                let held = q.mask.intersects(KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3);
                on(Ev::Motion { x: q.root_x as f64, y: q.root_y as f64, dx: rdx, dy: rdy, button: held, alt: u16::from(q.mask) & 0x8 != 0 });
            }
        }
        if !any {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
