//! Sharing this screen with a `mirror_sink` (§8.7): one stream at a time, grabbed, scaled, encoded and sent as
//! video frames; flow control from `features::mirror`.

use features::mirror::{self, Flow};
use media::{encode::H264, scale};
use net::host::Sessions;
use platform::capture::Capture;
use protocol::message::{msg, Read};
use serde_json::Value;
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

pub async fn run(sessions: Sessions, mut rx: mpsc::UnboundedReceiver<ToMirror>) {
    let mut current: Option<Stream> = None;
    while let Some(m) = rx.recv().await {
        match m {
            ToMirror::Message { peer, msg: m, cursor } => match m.t() {
                Some("mirror_start") => {
                    if let Some(s) = current.take() {
                        let _ = s.stop.send(Ctl::Stop);
                        if s.peer != peer {
                            sessions.send(&s.peer, msg("mirror_stop").str("reason", "replaced").build());
                        }
                    }
                    let Some(req) = mirror::parse_start(&m) else {
                        sessions.send(&peer, msg("error").str("code", "mirror_codec").build());
                        sessions.send(&peer, msg("mirror_stop").str("reason", "codec").build());
                        continue;
                    };
                    let (tx, ctl) = mpsc::unbounded_channel();
                    let (s, p) = (sessions.clone(), peer.clone());
                    std::thread::Builder::new().name("mirror".into()).spawn(move || stream(s, p, req, cursor, ctl)).ok();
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
                            current = None;
                        }
                    }
                }
                None => {}
            },
            ToMirror::Gone { peer } => {
                if current.as_ref().is_some_and(|s| s.peer == peer) {
                    let _ = current.take().unwrap().stop.send(Ctl::Stop);
                }
            }
        }
    }
}

/// The stream itself: a grabber thread (grab + convert) feeding the encoder loop here, so a frame costs only the
/// slower of the two stages. The grabber always hands over the newest picture; a stale one is never queued.
fn stream(sessions: Sessions, peer: String, req: mirror::Request, cursor_shapes: bool, mut ctl: mpsc::UnboundedReceiver<Ctl>) {
    let fail = |code: &str, reason: &str| {
        sessions.send(&peer, msg("error").str("code", code).build());
        sessions.send(&peer, msg("mirror_stop").str("reason", reason).build());
    };
    // Wayland: the desktop may ask "share your screen?" the first time; the size is known once a frame arrives.
    let Ok(cap) = Capture::open() else { return fail("mirror_permission", "denied") };
    let waited = Instant::now();
    while cap.grab().is_none() && waited.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (cw, ch) = cap.size();
    if cw == 0 || ch == 0 {
        return fail("mirror_permission", "timeout");
    }
    let (w, h) = mirror::fit(cw as u32, ch as u32, req.max_w, req.max_h);
    // A viewer that shows the shape with its own pointer gets the shape, not a pointer drawn into the picture.
    cap.set_draw_cursor(!cursor_shapes);
    let fps = req.fps; // what the sink asked for (up to 120)
    let Ok(mut enc) = H264::new(w as usize, h as usize, fps, req.bitrate) else { return fail("mirror_codec", "encoder") };
    sessions.send(&peer, mirror::info(w, h, fps, cw as u32, ch as u32));
    let period = Duration::from_micros(1_000_000 / fps as u64);

    // Grabber: one picture per period into a single-slot mailbox (newest wins).
    let slot: std::sync::Arc<(std::sync::Mutex<Option<scale::I420>>, std::sync::Condvar)> = Default::default();
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let grabber = {
        let (slot, running) = (slot.clone(), running.clone());
        let (sessions, peer) = (sessions.clone(), peer.clone());
        std::thread::Builder::new().name("mirror-grab".into()).spawn(move || {
            let mut shape = "";
            // Only a new frame is turned into a picture: a full-screen copy and conversion for an unchanged screen was
            // most of the work. A still screen is sent again every REPEAT_MS so the viewer keeps acking (§8.7).
            let (mut seen, mut pushed) = (None::<u64>, Instant::now());
            while running.load(std::sync::atomic::Ordering::Relaxed) {
                let t = Instant::now();
                let now_seq = cap.seq();
                let fresh = now_seq.is_none() || now_seq != seen || pushed.elapsed() >= Duration::from_millis(mirror::REPEAT_MS);
                if !fresh {
                    std::thread::sleep(Duration::from_millis(2).min(period));
                    continue;
                }
                if let Some((px, stride)) = cap.grab().filter(|(px, stride)| px.len() >= stride * ch && *stride >= cw * 4) {
                    seen = now_seq;
                    pushed = Instant::now();
                    let pic = scale::bgrx_to_i420(&px, cw, ch, stride, w as usize, h as usize);
                    *slot.0.lock().unwrap() = Some(pic);
                    slot.1.notify_one();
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
                if let Some(rest) = period.checked_sub(t.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
        })
    };
    if grabber.is_err() {
        return fail("mirror_permission", "denied");
    }

    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut flow = Flow::new(now());
    let mut last_pts = 0u64;
    let end = |running: &std::sync::atomic::AtomicBool| running.store(false, std::sync::atomic::Ordering::Relaxed);
    loop {
        while let Ok(c) = ctl.try_recv() {
            match c {
                Ctl::Ack(pts) => flow.on_ack(pts, now()),
                Ctl::Key => flow.on_key_request(),
                Ctl::Stop => return end(&running),
            }
        }
        if flow.stalled(now()) {
            sessions.send(&peer, msg("mirror_stop").str("reason", "no ack").build());
            return end(&running);
        }
        // The newest picture, waiting at most one period for it.
        let pic = {
            let mut g = slot.0.lock().unwrap();
            if g.is_none() {
                g = slot.1.wait_timeout(g, period).unwrap().0;
            }
            g.take()
        };
        let Some(pic) = pic else { continue };
        if !flow.can_send() {
            continue; // the sink is behind: drop this picture rather than queue it
        }
        let key = flow.want_key(now());
        if let Ok((au, is_key)) = enc.encode(&pic, key) {
            if !au.is_empty() {
                let pts = (start.elapsed().as_micros() as u64).max(last_pts + 1);
                last_pts = pts;
                if !sessions.send_binary(&peer, mirror::frame(pts, is_key, &au)) {
                    return end(&running); // the sink is gone
                }
                flow.sent(pts, is_key, now());
            }
        }
    }
}
