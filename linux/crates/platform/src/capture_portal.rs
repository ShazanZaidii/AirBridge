//! Controlling another device through a screen edge on Wayland: the InputCapture portal (GNOME 45+, KDE Plasma 6.1+)
//! catches the pointer on barrier lines where a device sits, and its input then arrives over libei (`reis`) instead of
//! going to this desktop. The same events as the X11 watcher come out, so `features::edge` decides the same way.
//!
//! The session is only asked for once a device sits on an edge (the desktop may ask the user to allow it), and then
//! kept: KDE turns the session off for a moment every time barriers are set or the screens change, and asking for a
//! new one would ask the user again (#37).

use crate::edges::{barriers, span, union, widen, widen_exclusive, Charge, Line, Side, Step, Zone};
use crate::pointer::{Cmd, EdgeWatch, Ev};
use ashpd::desktop::input_capture::{ActivatedBarrier, Barrier, Capabilities, InputCapture};
use ashpd::desktop::Session;
use futures_util::StreamExt;
use reis::ei;
use reis::event::{DeviceCapability, EiEvent};
use std::num::NonZeroU32;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub fn start(on: impl FnMut(Ev) + Send + 'static) -> Result<EdgeWatch, String> {
    let (tx, rx) = mpsc::unbounded_channel::<Cmd>();
    std::thread::Builder::new()
        .name("input-capture".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(run(rx, Box::new(on)));
        })
        .map_err(|e| e.to_string())?;
    Ok(EdgeWatch::new(Box::new(move |c| {
        let _ = tx.send(c);
    })))
}

type On = Box<dyn FnMut(Ev) + Send>;

async fn run(mut rx: mpsc::UnboundedReceiver<Cmd>, mut on: On) {
    let mut edges: Vec<(Side, f64, f64)> = vec![];
    loop {
        // Wait until some device sits on an edge before asking the desktop.
        while edges.is_empty() {
            match rx.recv().await {
                Some(Cmd::Edges(e)) => edges = e,
                Some(_) => {}
                None => return,
            }
        }
        match session(&mut rx, &mut on, &mut edges).await {
            Ok(()) => return,
            Err(e) => {
                eprintln!("airbridge: input capture: {e}");
                on(Ev::PortalStatus(Some(e)));
                // The desktop has the pointer back by now; if it was on another device, say so, or this computer would
                // still think it controls that device. Nothing happens when it wasn't.
                on(Ev::Lost);
                // Wait for a layout change or an explicit Retry from the Displays page.
                loop {
                    match rx.recv().await {
                        Some(Cmd::Edges(e)) => {
                            edges = e;
                            if !edges.is_empty() {
                                break;
                            }
                        }
                        Some(Cmd::RetryPortal) => {
                            if !edges.is_empty() {
                                break;
                            }
                        }
                        Some(_) => {}
                        None => return,
                    }
                }
            }
        }
    }
}

enum State {
    Idle,
    Charging { id: Option<u32>, charge: Charge },
    Forwarding { id: Option<u32> },
    /// Caught where no device sits on the edge (KDE: barriers fill whole edges). Held while the push goes on, so one
    /// push is one capture and one "Input Capture Started" notice, not one for every move (#37: it flashed); given back
    /// when the pointer turns inward, slides along, or rests. Sliding into a device's part goes on like any push.
    Outside { id: Option<u32>, barrier: u32, at: (f64, f64), last: u64 },
}

struct Desk {
    origin: (i32, i32),
    size: (i32, i32),
    /// Barrier id - 1 → the side it's on, and the parts along it where a device sits (None: all of it).
    sides: Vec<(Side, Option<Vec<(i32, i32)>>)>,
}

impl Desk {
    /// The barrier `id` caught the pointer at `(x, y)`: the side, if a device sits right there.
    fn side_of(&self, id: u32) -> Option<Side> {
        self.sides.get((id as usize).checked_sub(1)?).map(|s| s.0)
    }

    /// `(x, y)` moved onto the outer edge of `side`, where the controller looks for it.
    fn on_edge(&self, side: Side, (x, y): (f64, f64)) -> (f64, f64) {
        let (ox, oy, w, h) = (self.origin.0 as f64, self.origin.1 as f64, self.size.0 as f64, self.size.1 as f64);
        match side {
            Side::Left => (ox, y.clamp(oy, oy + h - 1.0)),
            Side::Right => (ox + w - 1.0, y.clamp(oy, oy + h - 1.0)),
            Side::Top => (x.clamp(ox, ox + w - 1.0), oy),
            Side::Bottom => (x.clamp(ox, ox + w - 1.0), oy + h - 1.0),
        }
    }

    fn hit(&self, id: u32, (x, y): (f64, f64)) -> Option<Side> {
        let (side, parts) = self.sides.get((id as usize).checked_sub(1)?)?;
        let at = if side.vertical() { y } else { x }.floor() as i32;
        match parts {
            Some(parts) if !parts.iter().any(|&(a, b)| (a..=b).contains(&at)) => None,
            _ => Some(*side),
        }
    }
}

/// `AIRBRIDGE_DEBUG_CAPTURE=1`: every barrier, activation and release in the log (for a desktop we can't watch).
fn debug() -> bool {
    std::env::var_os("AIRBRIDGE_DEBUG_CAPTURE").is_some()
}

fn set_of(lines: &[(Side, Line)]) -> Vec<Barrier> {
    lines.iter().enumerate().filter_map(|(i, (_, p))| Some(Barrier::new(NonZeroU32::new(i as u32 + 1)?, *p))).collect()
}

/// Sets the barriers for `edges` on the current zones and turns capture on.
async fn apply(ic: &InputCapture<'_>, s: &Session<'_, InputCapture<'_>>, edges: &[(Side, f64, f64)]) -> Result<Desk, String> {
    let z = ic.zones(s).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
    let list: Vec<Zone> = z.regions().iter().map(|r| (r.x_offset(), r.y_offset(), r.width(), r.height())).collect();
    let lines = barriers(&list, edges);
    if debug() {
        eprintln!("airbridge: capture: zones {list:?}, edges {edges:?} -> barriers {lines:?}");
    }
    let r = ic.set_pointer_barriers(s, &set_of(&lines), z.zone_set()).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
    let mut sides: Vec<(Side, Option<Vec<(i32, i32)>>)> = lines.iter().map(|l| (l.0, None)).collect();
    let refused: Vec<usize> = r.failed_barriers().iter().map(|id| id.get() as usize - 1).collect();
    if !refused.is_empty() {
        // KDE only takes a barrier that fills a display's edge: there the whole edge catches the pointer, and outside
        // the device's part it goes straight back (`Desk::hit`). Two devices on one display's edge share its barrier.
        let mut wide: Vec<(Side, Line)> = vec![];
        let mut parts: Vec<Vec<(i32, i32)>> = vec![];
        let mut kept: Vec<bool> = vec![];
        for (i, &(side, line)) in lines.iter().enumerate() {
            let (line, part) = match refused.contains(&i).then(|| widen(&list, side, line)).flatten() {
                Some(w) => (w, Some(span(side, line))),
                None => (line, None),
            };
            match wide.iter().position(|w| *w == (side, line)) {
                Some(j) => {
                    if let Some(p) = part {
                        parts[j].push(p);
                    }
                }
                None => {
                    wide.push((side, line));
                    kept.push(part.is_none());
                    parts.push(part.into_iter().collect());
                }
            }
        }
        let r2 = ic.set_pointer_barriers(s, &set_of(&wide), z.zone_set()).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
        if !r2.failed_barriers().is_empty() {
            // Some older portal / compositor builds expect exclusive end coordinates (x + w / y + h).
            let wide_ex: Vec<(Side, Line)> = wide.iter().map(|&(side, line)| (side, widen_exclusive(&list, side, line).unwrap_or(line))).collect();
            let r3 = ic.set_pointer_barriers(s, &set_of(&wide_ex), z.zone_set()).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
            if !r3.failed_barriers().is_empty() {
                eprintln!("airbridge: input capture: barriers refused even on a whole edge: {:?}", r3.failed_barriers());
            }
        }
        eprintln!("airbridge: input capture: {} barrier(s) only on whole edges", refused.len());
        sides = wide.iter().zip(parts).zip(kept).map(|((w, p), k)| (w.0, if k { None } else { Some(p) })).collect();
    }
    // Setting barriers turns capture off on KDE; Enable on a session that is still on only fails, which is fine.
    if let Err(e) = ic.enable(s).await {
        eprintln!("airbridge: input capture: enable: {e}");
    }
    let (ux, uy, uw, uh) = union(&list).unwrap_or((0, 0, 0, 0));
    Ok(Desk { origin: (ux, uy), size: (uw, uh), sides })
}

async fn session(rx: &mut mpsc::UnboundedReceiver<Cmd>, on: &mut On, edges: &mut Vec<(Side, f64, f64)>) -> Result<(), String> {
    let e = |e: ashpd::Error| e.to_string();
    let ic = InputCapture::new().await.map_err(e)?;
    let (s, caps) = ic.create_session(None, Capabilities::Keyboard | Capabilities::Pointer).await.map_err(e)?;
    if !caps.contains(Capabilities::Pointer) {
        return Err("the desktop gives no pointer".into());
    }
    let fd = ic.connect_to_eis(&s).await.map_err(e)?;
    let ctx = ei::Context::new(UnixStream::from(fd)).map_err(|e| e.to_string())?;
    let (_conn, mut ei_events) = ctx.handshake_tokio("AirBridge", ei::handshake::ContextType::Receiver).await.map_err(|e| e.to_string())?;
    let mut activated = ic.receive_activated().await.map_err(e)?;
    let mut deactivated = ic.receive_deactivated().await.map_err(e)?;
    let mut zones_changed = ic.receive_zones_changed().await.map_err(e)?;
    let mut disabled = ic.receive_disabled().await.map_err(e)?;
    let mut desk = apply(&ic, &s, edges).await?;
    on(Ev::PortalStatus(None));
    on(Ev::Screen { w: desk.size.0 as f64, h: desk.size.1 as f64 });
    eprintln!("airbridge: input capture on, {} barrier(s)", desk.sides.len());
    // When the desktop turned capture off: often (KDE, see the top), so only many in a row mean it means it.
    let mut offs: Vec<Instant> = vec![];

    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut state = State::Idle;
    // The newest activation: KDE's Deactivated may never arrive (the portal didn't pass it on, Plasma 6.8), so a new
    // Activated while one is in progress means that one ended. Giving back an old id, KDE kept the pointer: dead here,
    // the device's cursor stuck at its edge until a disconnect (#37).
    let mut latest: Option<u32> = None;
    // Alt held, from what libei says once the desktop lends the keyboard (its modifiers, and Alt keys pressed since):
    // "Also hold Alt to cross" needs it, and it said "held" on every push before (#37: the setting did nothing).
    let mut alt = false;
    let mut tick = tokio::time::interval(Duration::from_millis(40));
    // A frame's scroll: wheel notches win over the smooth deltas a wheel may also send.
    let (mut notches, mut smooth) = ((0.0f64, 0.0f64), (0.0f64, 0.0f64));
    let rel = |d: &Desk, (x, y): (f64, f64)| (x - d.origin.0 as f64, y - d.origin.1 as f64);
    loop {
        tokio::select! {
            ev = ei_events.next() => {
                let Some(ev) = ev else { return Err("the desktop closed input capture".into()) };
                let ev = ev.map_err(|e| e.to_string())?;
                match ev {
                    EiEvent::SeatAdded(a) => {
                        a.seat.bind_capabilities(DeviceCapability::Pointer | DeviceCapability::Keyboard | DeviceCapability::Button | DeviceCapability::Scroll);
                        let _ = ctx.flush();
                    }
                    EiEvent::Disconnected(_) => return Err("the desktop ended input capture".into()),
                    EiEvent::PointerMotion(m) => {
                        let (dx, dy) = (m.dx as f64, m.dy as f64);
                        match &mut state {
                            State::Charging { id, charge } => {
                                let step = charge.motion(dx, dy, now());
                                let (x, y) = rel(&desk, desk.on_edge(charge.side, charge.position()));
                                on(Ev::Motion { x, y, dx, dy, button: false, alt });
                                if let Step::Release(x, y) = step {
                                    let _ = ic.release(&s, latest.or(*id), Some((x, y))).await;
                                    state = State::Idle;
                                }
                            }
                            State::Forwarding { .. } => on(Ev::Moved { dx, dy }),
                            State::Outside { id, barrier, at, last } => {
                                *last = now();
                                let side = desk.side_of(*barrier).unwrap_or(Side::Right);
                                let (out, along) = match side { Side::Right => (dx, dy), Side::Left => (-dx, dy), Side::Bottom => (dy, dx), Side::Top => (-dy, dx) };
                                if side.vertical() { at.1 += along } else { at.0 += along }
                                let p = desk.on_edge(side, *at);
                                *at = p;
                                if desk.hit(*barrier, p).is_some() {
                                    // Slid along the edge into where a device sits, still pushing: the push goes on there.
                                    if debug() {
                                        eprintln!("airbridge: capture: slid into a device's part at {p:?}");
                                    }
                                    state = State::Charging { id: *id, charge: Charge::new(side, p, now()) };
                                } else if out < -0.5 || (along.abs() > 1.0 && along.abs() > 2.0 * out.abs()) {
                                    // Turning inward or moving along the edge: the pointer is the desktop's again, where it is.
                                    let (id, p) = (latest.or(*id), p);
                                    let _ = ic.release(&s, id, Some(p)).await;
                                    state = State::Idle;
                                }
                            }
                            State::Idle => {}
                        }
                    }
                    EiEvent::Button(b) => match &state {
                        State::Forwarding { .. } => {
                            let down = b.state == ei::button::ButtonState::Press;
                            match b.button {
                                0x110 => on(Ev::Button { b: 0, down }),
                                0x111 => on(Ev::Button { b: 1, down }),
                                0x112 => on(Ev::Button { b: 2, down }),
                                _ => {}
                            }
                        }
                        // A click while measuring the push: it was meant for here.
                        State::Charging { id, charge } => {
                            let (x, y) = charge.position();
                            let _ = ic.release(&s, latest.or(*id), Some((x, y))).await;
                            state = State::Idle;
                        }
                        State::Outside { id, at, .. } => {
                            let _ = ic.release(&s, latest.or(*id), Some(*at)).await;
                            state = State::Idle;
                        }
                        State::Idle => {}
                    },
                    EiEvent::ScrollDiscrete(d) => {
                        notches.0 += d.discrete_dx as f64 / 120.0;
                        notches.1 += d.discrete_dy as f64 / 120.0;
                    }
                    EiEvent::ScrollDelta(d) => {
                        smooth.0 += d.dx as f64;
                        smooth.1 += d.dy as f64;
                    }
                    EiEvent::Frame(_) => {
                        if matches!(state, State::Forwarding { .. }) {
                            if notches != (0.0, 0.0) {
                                on(Ev::Scroll { dx: notches.0, dy: notches.1, px: false });
                            } else if smooth != (0.0, 0.0) {
                                on(Ev::Scroll { dx: smooth.0, dy: smooth.1, px: true });
                            }
                        }
                        notches = (0.0, 0.0);
                        smooth = (0.0, 0.0);
                    }
                    // XKB's Mod1 is Alt in every usual keymap.
                    EiEvent::KeyboardModifiers(m) => {
                        alt = m.depressed & (1 << 3) != 0;
                        if debug() {
                            eprintln!("airbridge: capture: modifiers {:#x} (alt {alt})", m.depressed);
                        }
                    }
                    // libei key codes are Linux key codes.
                    EiEvent::KeyboardKey(k) => {
                        let down = k.state == ei::keyboard::KeyState::Press;
                        if k.key == 56 || k.key == 100 {
                            alt = down; // KEY_LEFTALT, KEY_RIGHTALT
                        }
                        if matches!(state, State::Forwarding { .. }) {
                            on(Ev::Key { code: k.key as u16, down });
                        }
                    }
                    _ => {}
                }
            }
            a = activated.next() => {
                let Some(a) = a else { return Err("no activation signal".into()) };
                latest = a.activation_id().or(latest);
                if !matches!(state, State::Idle) {
                    // Activated again without a Deactivated in between: the old one is over, this id is the one to give back.
                    if debug() {
                        eprintln!("airbridge: capture: activated again ({:?}) while busy: taking the new id", a.activation_id());
                    }
                    match &mut state {
                        State::Charging { id, .. } | State::Forwarding { id } | State::Outside { id, .. } => *id = a.activation_id(),
                        State::Idle => {}
                    }
                    continue;
                }
                let at = a.cursor_position().map(|(x, y)| (x as f64, y as f64));
                let side = match (a.barrier_id(), at) {
                    (Some(ActivatedBarrier::Barrier(id)), Some(p)) => desk.hit(id.get(), p),
                    _ => None,
                };
                if debug() {
                    eprintln!("airbridge: capture: activated barrier {:?} at {at:?} -> {side:?} (sides {:?}, origin {:?}, size {:?})", a.barrier_id(), desk.sides, desk.origin, desk.size);
                }
                match (side, at) {
                    (Some(side), Some((x, y))) => {
                        // Keep the barrier's own coordinate for Release (on staggered monitors it may not lie on the
                        // global bounding box); on_edge maps it onto the union edge when reporting to the controller.
                        state = State::Charging { id: a.activation_id(), charge: Charge::new(side, (x, y), now()) };
                    }
                    (None, Some(p)) => match a.barrier_id() {
                        // Where no device sits: held for this push (one capture, one notice), see State::Outside.
                        Some(ActivatedBarrier::Barrier(b)) if desk.side_of(b.get()).is_some() => {
                            state = State::Outside { id: a.activation_id(), barrier: b.get(), at: p, last: now() };
                        }
                        _ => {
                            let _ = ic.release(&s, a.activation_id(), at).await;
                        }
                    },
                    _ => {
                        let _ = ic.release(&s, a.activation_id(), at).await;
                    }
                }
            }
            d = deactivated.next() => {
                if d.is_none() {
                    return Err("no deactivation signal".into());
                }
                if debug() {
                    eprintln!("airbridge: capture: deactivated (was {})", match state { State::Idle => "idle", State::Charging { .. } => "charging", State::Forwarding { .. } => "forwarding", State::Outside { .. } => "outside" });
                }
                if matches!(state, State::Forwarding { .. }) {
                    on(Ev::Lost);
                }
                state = State::Idle;
            }
            z = zones_changed.next() => {
                if z.is_none() {
                    return Err("no zones signal".into());
                }
                // New zones end the old barriers (KDE clears them and turns capture off): set them again.
                desk = apply(&ic, &s, edges).await?;
                on(Ev::Screen { w: desk.size.0 as f64, h: desk.size.1 as f64 });
            }
            d = disabled.next() => {
                if d.is_none() {
                    return Err("no disabled signal".into());
                }
                if debug() {
                    eprintln!("airbridge: capture: disabled");
                }
                if matches!(state, State::Forwarding { .. }) {
                    on(Ev::Lost);
                }
                state = State::Idle;
                // KDE says this after every SetPointerBarriers and screen change; the barriers it keeps (or new zones
                // follow), so turning it back on is all. Many times within seconds: it really means off.
                let t = Instant::now();
                offs.retain(|o| t.duration_since(*o) < Duration::from_secs(10));
                offs.push(t);
                if offs.len() > 6 {
                    return Err("the desktop turned input capture off".into());
                }
                let _ = ic.enable(&s).await;
            }
            c = rx.recv() => match c {
                None => return Ok(()),
                Some(Cmd::Grab) => {
                    if let State::Charging { id, .. } = state {
                        state = State::Forwarding { id };
                    }
                }
                Some(Cmd::Release { x, y }) => {
                    let id = match state {
                        State::Charging { id, .. } | State::Forwarding { id } | State::Outside { id, .. } => latest.or(id),
                        State::Idle => latest,
                    };
                    if debug() {
                        eprintln!("airbridge: capture: release {id:?} at ({x}, {y}) + origin {:?}", desk.origin);
                    }
                    let _ = ic.release(&s, id, Some((x + desk.origin.0 as f64, y + desk.origin.1 as f64))).await;
                    state = State::Idle;
                }
                // The same layout again (a device reconnecting, a settings page saved) changes nothing.
                // A capture in progress that this ends, the desktop says itself (Disabled, Deactivated).
                Some(Cmd::Edges(e)) if e != *edges => {
                    *edges = e;
                    desk = apply(&ic, &s, edges).await?;
                }
                Some(Cmd::Edges(_)) | Some(Cmd::RetryPortal) => {}
                // §8.8 carrying is X11 only (Wayland gives a drag to no app but the one under it).
                Some(Cmd::Keyboard(_)) => {} // not lent here (no `kb_guest`)
                Some(Cmd::Strip(_)) | Some(Cmd::Carry) => {}
            },
            _ = tick.tick() => {
                if let State::Charging { id, charge } = &state {
                    if let Step::Release(x, y) = charge.tick(now()) {
                        let _ = ic.release(&s, latest.or(*id), Some((x, y))).await;
                        state = State::Idle;
                    }
                }
                // Held where no device sits, and the hand stopped: give the pointer back.
                if let State::Outside { id, at, last, .. } = &state {
                    if now().saturating_sub(*last) > 250 {
                        let _ = ic.release(&s, latest.or(*id), Some(*at)).await;
                        state = State::Idle;
                    }
                }
            }
        }
    }
}
