//! Sharing this screen with a `mirror_sink` (§8.7): one stream at a time, grabbed, scaled, encoded and sent as
//! video frames; flow control and adaptive bitrate from `features::mirror`.

use features::mirror::{self, DisplayEntry, Flow};
use media::{encode::H264, scale};
use net::host::Sessions;
use platform::capture::Capture;
use protocol::message::{msg, Read};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToMirror {
    /// `cursor`: the sink shows the cursor shape with its own pointer (`mirror_cursor` cap), so it isn't drawn in.
    Message { peer: String, msg: Value, cursor: bool },
    Gone { peer: String },
}

pub fn is_mirror(t: &str) -> bool {
    matches!(t, "mirror_start" | "mirror_ack" | "mirror_key" | "mirror_stop")
}

/// Whether this session can share its screen at all (X11, or Wayland with the ScreenCast portal).
pub fn available() -> bool {
    Capture::possible()
}

struct Stream {
    peer: String,
    stop: mpsc::UnboundedSender<Ctl>,
}

enum Ctl {
    Ack(u64),
    Key,
    Stop,
}

pub async fn run(
    sessions: Sessions,
    to_control: mpsc::UnboundedSender<crate::control::ToControl>,
    mut rx: mpsc::UnboundedReceiver<ToMirror>,
) {
    let mut current: Option<Stream> = None;
    let gen = Arc::new(AtomicU64::new(0));
    while let Some(m) = rx.recv().await {
        match m {
            ToMirror::Message { peer, msg: m, cursor } => match m.t() {
                Some("mirror_start") => {
                    if let Some(s) = current.take() {
                        let _ = s.stop.send(Ctl::Stop);
                        if s.peer != peer {
                            sessions.send(&s.peer, msg("mirror_stop").str("reason", "replaced").build());
                            let _ = to_control.send(crate::control::ToControl::MirrorBounds { peer: s.peer, bounds: None });
                        }
                    }
                    let Some(req) = mirror::parse_start(&m) else {
                        sessions.send(&peer, msg("error").str("code", "mirror_codec").build());
                        sessions.send(&peer, msg("mirror_stop").str("reason", "codec").build());
                        continue;
                    };
                    let my_gen = gen.fetch_add(1, Ordering::SeqCst) + 1;
                    let (tx, ctl) = mpsc::unbounded_channel();
                    let (s, p, tc, g) = (sessions.clone(), peer.clone(), to_control.clone(), gen.clone());
                    std::thread::Builder::new()
                        .name("mirror".into())
                        .spawn(move || stream(s, p, req, cursor, ctl, tc, g, my_gen))
                        .ok();
                    current = Some(Stream { peer, stop: tx });
                }
                Some(t) => {
                    if let Some(s) = current.as_ref().filter(|s| s.peer == peer) {
                        let c = match t {
                            "mirror_ack" => Ctl::Ack(m.u("pts").unwrap_or(0)),
                            "mirror_key" => Ctl::Key,
                            _ => Ctl::Stop,
                        };
                        let stop = matches!(c, Ctl::Stop);
                        let _ = s.stop.send(c);
                        if stop {
                            let _ = to_control.send(crate::control::ToControl::MirrorBounds { peer: s.peer.clone(), bounds: None });
                            current = None;
                        }
                    }
                }
                None => {}
            },
            ToMirror::Gone { peer } => {
                if current.as_ref().is_some_and(|s| s.peer == peer) {
                    let _ = current.take().unwrap().stop.send(Ctl::Stop);
                    let _ = to_control.send(crate::control::ToControl::MirrorBounds { peer, bounds: None });
                }
            }
        }
    }
}

struct BoundsGuard {
    peer: String,
    to_control: mpsc::UnboundedSender<crate::control::ToControl>,
    gen: Arc<AtomicU64>,
    my_gen: u64,
}

impl Drop for BoundsGuard {
    fn drop(&mut self) {
        if self.gen.load(Ordering::SeqCst) == self.my_gen {
            let _ = self.to_control.send(crate::control::ToControl::MirrorBounds { peer: self.peer.clone(), bounds: None });
        }
    }
}

struct Mailbox {
    /// Newest converted picture waiting for the encoder (single slot, newest wins).
    ready: Option<scale::I420>,
    /// Recycled I420 buffer returned by the encoder so conversion allocates nothing in steady state.
    spare: Option<scale::I420>,
    /// Gates the grabber on `flow.can_send()` so CPU is not wasted while the sink window is full.
    accept: bool,
    running: bool,
}

/// The stream itself: a grabber thread (grab + convert) feeding the encoder loop here, so a frame costs only the
/// slower of the two stages. The grabber always hands over the newest picture; stale ones are never queued, idle
/// refreshes re-encode the cached I420 directly, and the grabber pauses when `flow.can_send()` is false.
#[allow(clippy::too_many_arguments)]
fn stream(
    sessions: Sessions,
    peer: String,
    req: mirror::Request,
    cursor_shapes: bool,
    mut ctl: mpsc::UnboundedReceiver<Ctl>,
    to_control: mpsc::UnboundedSender<crate::control::ToControl>,
    gen: Arc<AtomicU64>,
    my_gen: u64,
) {
    let _bounds_guard = BoundsGuard { peer: peer.clone(), to_control: to_control.clone(), gen, my_gen };
    let fail = |code: &str, reason: &str| {
        sessions.send(&peer, msg("error").str("code", code).build());
        sessions.send(&peer, msg("mirror_stop").str("reason", reason).build());
    };
    // Cap software encode frame rate so 120 Hz sinks do not overwhelm CPU encoding.
    let fps = req.fps.min(mirror::MAX_SOFT_FPS).max(1);
    // Wayland: the desktop may ask "share your screen?" the first time; the size is known once a frame arrives.
    let Ok(cap) = Capture::open_fps_display(fps, req.display_id.as_deref()) else { return fail("mirror_permission", "denied") };
    let waited = Instant::now();
    while cap.grab().is_none() && waited.elapsed() < Duration::from_secs(60) {
        while let Ok(c) = ctl.try_recv() {
            if matches!(c, Ctl::Stop) {
                return;
            }
        }
        let _ = cap.grab_wait(0, Duration::from_millis(50));
    }
    let (cw, ch) = cap.size();
    if cw == 0 || ch == 0 {
        return fail("mirror_permission", "timeout");
    }
    let (ox, oy, bw, bh) = cap.capture_bounds();
    if bw > 0 && bh > 0 {
        let _ = to_control.send(crate::control::ToControl::MirrorBounds {
            peer: peer.clone(),
            bounds: Some((ox as f64, oy as f64, bw as f64, bh as f64)),
        });
    }
    let (w, h) = mirror::fit(cw as u32, ch as u32, req.max_w, req.max_h);
    // A viewer that shows the shape with its own pointer gets the shape, not a pointer drawn into the picture.
    cap.set_draw_cursor(!cursor_shapes);
    let Ok(mut enc) = H264::new(w as usize, h as usize, fps, req.bitrate) else { return fail("mirror_codec", "encoder") };
    let displays: Vec<DisplayEntry> = cap
        .displays()
        .iter()
        .map(|d| DisplayEntry { id: d.id.clone(), name: d.name.clone(), w: d.w, h: d.h })
        .collect();
    sessions.send(&peer, mirror::info(w, h, fps, cw as u32, ch as u32, cap.display_id(), &displays));
    let period = Duration::from_micros(1_000_000 / fps as u64);

    let mailbox = Arc::new((
        Mutex::new(Mailbox { ready: None, spare: None, accept: true, running: true }),
        Condvar::new(),
    ));
    let grabber = {
        let mailbox = mailbox.clone();
        let (sessions, peer) = (sessions.clone(), peer.clone());
        std::thread::Builder::new().name("mirror-grab".into()).spawn(move || {
            let mut shape = "";
            let mut scaler = scale::Scaler::new();
            let mut work = scale::I420::new(w as usize, h as usize);
            let mut seen_seq = 0u64;
            let event_driven = cap.seq().is_some();

            loop {
                // Gate on encoder readiness / flow.can_send() so we do not burn CPU when the sink is full.
                {
                    let mut mb = mailbox.0.lock().unwrap();
                    while mb.running && !mb.accept {
                        mb = mailbox.1.wait_timeout(mb, Duration::from_millis(50)).unwrap().0;
                    }
                    if !mb.running {
                        return;
                    }
                }

                let t = Instant::now();
                let grabbed = if event_driven {
                    // Block on PipeWire's Condvar until a genuinely new frame arrives (zero work on static screen).
                    cap.grab_wait(seen_seq, period).map(|(fb, seq)| {
                        seen_seq = seq;
                        fb
                    })
                } else {
                    cap.grab()
                };

                if let Some(fb) = grabbed {
                    let (fw, fh) = if fb.width > 0 && fb.height > 0 { (fb.width, fb.height) } else { (cw, ch) };
                    if fb.data.len() >= fb.stride.saturating_mul(fh) && fb.stride >= fw * 4 {
                        scaler.convert(&fb.data, fw, fh, fb.stride, w as usize, h as usize, fb.rgbx, &mut work);
                        let mut mb = mailbox.0.lock().unwrap();
                        if !mb.running {
                            return;
                        }
                        // Hand off `work` into `ready`; recycle either an unconsumed `ready` or a returned `spare`.
                        let prev_ready = mb.ready.replace(work);
                        work = prev_ready
                            .or_else(|| mb.spare.take())
                            .unwrap_or_else(|| scale::I420::new(w as usize, h as usize));
                        mailbox.1.notify_all();
                    }
                    // The real cursor changed shape (a window edge, a text field, a link): tell the viewer.
                    if cursor_shapes {
                        let now = cap.cursor_name().map(|n| mirror::cursor_shape(&n)).unwrap_or("arrow");
                        if now != shape {
                            shape = now;
                            eprintln!("airbridge: cursor shape → {shape}");
                            sessions.send(&peer, mirror::cursor_message(shape));
                        }
                    }
                }

                if !event_driven {
                    if let Some(rest) = period.checked_sub(t.elapsed()) {
                        std::thread::sleep(rest);
                    }
                }
            }
        })
    };
    if grabber.is_err() {
        return fail("mirror_permission", "denied");
    }

    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut flow = Flow::with_request(now(), &req);
    let mut last_pts = 0u64;
    let mut cached: Option<scale::I420> = None;
    let mut last_sent = Instant::now();
    let repeat_dur = Duration::from_millis(mirror::REPEAT_MS);

    let stop_grabber = || {
        {
            let mut mb = mailbox.0.lock().unwrap();
            mb.running = false;
        }
        mailbox.1.notify_all();
    };

    loop {
        while let Ok(c) = ctl.try_recv() {
            match c {
                Ctl::Ack(pts) => {
                    if let Some(bps) = flow.on_ack(pts, now()) {
                        enc.set_bitrate(bps);
                    }
                }
                Ctl::Key => flow.on_key_request(),
                Ctl::Stop => {
                    stop_grabber();
                    return;
                }
            }
        }
        if flow.stalled(now()) {
            sessions.send(&peer, msg("mirror_stop").str("reason", "no ack").build());
            stop_grabber();
            return;
        }

        let can_send = flow.can_send();
        let new_pic = {
            let mut mb = mailbox.0.lock().unwrap();
            let was_accept = mb.accept;
            mb.accept = can_send;
            if can_send && !was_accept {
                mailbox.1.notify_all();
            }
            if !can_send {
                // Sink window full: briefly sleep so acks are processed promptly without spinning.
                drop(mb);
                std::thread::sleep(Duration::from_millis(3).min(period));
                continue;
            }
            if mb.ready.is_none() {
                let wait = if cached.is_some() {
                    repeat_dur.saturating_sub(last_sent.elapsed()).min(period)
                } else {
                    period
                };
                if !wait.is_zero() {
                    mb = mailbox.1.wait_timeout(mb, wait).unwrap().0;
                }
            }
            mb.ready.take()
        };

        let should_encode = if let Some(pic) = new_pic {
            if let Some(old) = cached.replace(pic) {
                mailbox.0.lock().unwrap().spare = Some(old);
            }
            true
        } else {
            // Static screen: re-encode the cached I420 directly without grabbing or converting again.
            cached.is_some() && (last_sent.elapsed() >= repeat_dur || flow.want_key(now()))
        };

        if !should_encode {
            continue;
        }
        let Some(pic) = cached.as_ref() else { continue };
        let t_ms = now();
        let key = flow.want_key(t_ms);
        if let Ok((au, is_key)) = enc.encode_at(pic, key, t_ms) {
            if !au.is_empty() {
                let pts = (start.elapsed().as_micros() as u64).max(last_pts + 1);
                if let Some(pkt) = mirror::frame_checked(pts, is_key, &au) {
                    last_pts = pts;
                    last_sent = Instant::now();
                    if !sessions.send_binary(&peer, pkt) {
                        stop_grabber();
                        return; // the sink is gone
                    }
                    flow.sent(pts, is_key, now());
                } else if let Some(bps) = flow.on_oversize(now()) {
                    enc.set_bitrate(bps);
                }
            }
        }
    }
}
