//! Controlling another device through a screen edge on Wayland: the InputCapture portal (GNOME 45+, KDE Plasma 6.1+)
//! catches the pointer on barrier lines where a device sits, and its input then arrives over libei (`reis`) instead of
//! going to this desktop. The same events as the X11 watcher come out, so `features::edge` decides the same way.
//!
//! The session is only asked for once a device sits on an edge (the desktop may ask the user to allow it).

use crate::edges::{barriers, union, Charge, Side, Step, Zone};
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
                // Try again when the layout changes (the user may have allowed it meanwhile).
                edges.clear();
            }
        }
    }
}

enum State {
    Idle,
    Charging { id: Option<u32>, charge: Charge },
    Forwarding { id: Option<u32> },
}

struct Desk {
    zones: Vec<Zone>,
    origin: (i32, i32),
    size: (i32, i32),
    /// Barrier id - 1 → the side it's on.
    sides: Vec<Side>,
}

async fn zones(ic: &InputCapture<'_>, s: &Session<'_, InputCapture<'_>>) -> Result<Vec<Zone>, String> {
    let z = ic.zones(s).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
    Ok(z.regions().iter().map(|r| (r.x_offset(), r.y_offset(), r.width(), r.height())).collect())
}

/// Sets the barriers for `edges` on the current zones; the side of each barrier id.
async fn apply(ic: &InputCapture<'_>, s: &Session<'_, InputCapture<'_>>, edges: &[(Side, f64, f64)]) -> Result<Desk, String> {
    let z = ic.zones(s).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
    let list: Vec<Zone> = z.regions().iter().map(|r| (r.x_offset(), r.y_offset(), r.width(), r.height())).collect();
    let lines = barriers(&list, edges);
    let set: Vec<Barrier> = lines.iter().enumerate().filter_map(|(i, (_, p))| Some(Barrier::new(NonZeroU32::new(i as u32 + 1)?, *p))).collect();
    let r = ic.set_pointer_barriers(s, &set, z.zone_set()).await.map_err(|e| e.to_string())?.response().map_err(|e| e.to_string())?;
    if !r.failed_barriers().is_empty() {
        eprintln!("airbridge: input capture: barriers refused: {:?}", r.failed_barriers());
    }
    let (ux, uy, uw, uh) = union(&list).unwrap_or((0, 0, 0, 0));
    Ok(Desk { zones: list, origin: (ux, uy), size: (uw, uh), sides: lines.iter().map(|l| l.0).collect() })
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
    on(Ev::Screen { w: desk.size.0 as f64, h: desk.size.1 as f64 });
    ic.enable(&s).await.map_err(e)?;
    eprintln!("airbridge: input capture on, {} barrier(s)", desk.sides.len());

    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut state = State::Idle;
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
                                let (x, y) = rel(&desk, charge.position());
                                on(Ev::Motion { x, y, dx, dy, button: false });
                                if let Step::Release(x, y) = step {
                                    let _ = ic.release(&s, *id, Some((x, y))).await;
                                    state = State::Idle;
                                }
                            }
                            State::Forwarding { .. } => on(Ev::Moved { dx, dy }),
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
                            let _ = ic.release(&s, *id, Some((x, y))).await;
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
                    // libei key codes are Linux key codes.
                    EiEvent::KeyboardKey(k) if matches!(state, State::Forwarding { .. }) => {
                        on(Ev::Key { code: k.key as u16, down: k.state == ei::keyboard::KeyState::Press });
                    }
                    _ => {}
                }
            }
            a = activated.next() => {
                let Some(a) = a else { return Err("no activation signal".into()) };
                if !matches!(state, State::Idle) {
                    continue;
                }
                let side = match a.barrier_id() {
                    Some(ActivatedBarrier::Barrier(id)) => desk.sides.get(id.get() as usize - 1).copied(),
                    _ => None,
                };
                let at = a.cursor_position().map(|(x, y)| (x as f64, y as f64));
                match (side, at) {
                    (Some(side), Some((x, y))) => {
                        // Keep the point exactly on the outer edge, where the controller looks for it.
                        let (ox, oy, w, h) = (desk.origin.0 as f64, desk.origin.1 as f64, desk.size.0 as f64, desk.size.1 as f64);
                        let p = match side {
                            Side::Left => (ox, y),
                            Side::Right => (ox + w - 1.0, y),
                            Side::Top => (x, oy),
                            Side::Bottom => (x, oy + h - 1.0),
                        };
                        state = State::Charging { id: a.activation_id(), charge: Charge::new(side, p, now()) };
                    }
                    _ => {
                        let _ = ic.release(&s, a.activation_id(), at).await;
                    }
                }
            }
            d = deactivated.next() => {
                if d.is_none() {
                    return Err("no deactivation signal".into());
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
                if zones(&ic, &s).await.ok().as_ref() != Some(&desk.zones) {
                    desk = apply(&ic, &s, edges).await?;
                    on(Ev::Screen { w: desk.size.0 as f64, h: desk.size.1 as f64 });
                }
            }
            _ = disabled.next() => return Err("the desktop turned input capture off".into()),
            c = rx.recv() => match c {
                None => return Ok(()),
                Some(Cmd::Grab) => {
                    if let State::Charging { id, .. } = state {
                        state = State::Forwarding { id };
                    }
                }
                Some(Cmd::Release { x, y }) => {
                    let id = match state {
                        State::Charging { id, .. } | State::Forwarding { id } => id,
                        State::Idle => None,
                    };
                    let _ = ic.release(&s, id, Some((x + desk.origin.0 as f64, y + desk.origin.1 as f64))).await;
                    state = State::Idle;
                }
                Some(Cmd::Edges(e)) => {
                    *edges = e;
                    desk = apply(&ic, &s, edges).await?;
                }
                // §8.8 carrying is X11 only (Wayland gives a drag to no app but the one under it).
                Some(Cmd::Strip(_)) | Some(Cmd::Carry) => {}
            },
            _ = tick.tick() => {
                if let State::Charging { id, charge } = &state {
                    if let Step::Release(x, y) = charge.tick(now()) {
                        let _ = ic.release(&s, *id, Some((x, y))).await;
                        state = State::Idle;
                    }
                }
            }
        }
    }
}
