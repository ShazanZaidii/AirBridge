//! Sharing this screen with a `mirror_sink` (§8.7): one stream at a time, grabbed, scaled, encoded and sent as
//! video frames; flow control from `features::mirror`.

use features::mirror::{self, Flow};
use media::{encode::H264, scale};
use net::host::Sessions;
use platform::capture::X11Capture;
use protocol::message::{msg, Read};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToMirror {
    Message { peer: String, msg: Value },
    Gone { peer: String },
}

pub fn is_mirror(t: &str) -> bool {
    matches!(t, "mirror_start" | "mirror_ack" | "mirror_key" | "mirror_stop")
}

/// Whether this session can share its screen at all.
pub fn available() -> bool {
    X11Capture::open().is_ok()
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
            ToMirror::Message { peer, msg: m } => match m.t() {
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
                    std::thread::Builder::new().name("mirror".into()).spawn(move || stream(s, p, req, ctl)).ok();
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

/// The stream itself, on its own thread (grabbing and encoding are CPU work).
fn stream(sessions: Sessions, peer: String, req: mirror::Request, mut ctl: mpsc::UnboundedReceiver<Ctl>) {
    let fail = |code: &str, reason: &str| {
        sessions.send(&peer, msg("error").str("code", code).build());
        sessions.send(&peer, msg("mirror_stop").str("reason", reason).build());
    };
    let Ok(cap) = X11Capture::open() else { return fail("mirror_permission", "denied") };
    let (w, h) = mirror::fit(cap.w as u32, cap.h as u32, req.max_w, req.max_h);
    let fps = req.fps.min(30); // software encoding: 30 fps keeps it smooth without eating the CPU
    let Ok(mut enc) = H264::new(w as usize, h as usize, fps, req.bitrate) else { return fail("mirror_codec", "encoder") };
    sessions.send(&peer, mirror::info(w, h, fps, cap.w as u32, cap.h as u32));
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut flow = Flow::new(now());
    let period = Duration::from_micros(1_000_000 / fps as u64);
    let mut last_pts = 0u64;
    loop {
        let tick = Instant::now();
        while let Ok(c) = ctl.try_recv() {
            match c {
                Ctl::Ack(pts) => flow.on_ack(pts, now()),
                Ctl::Key => flow.on_key_request(),
                Ctl::Stop => return,
            }
        }
        if flow.stalled(now()) {
            sessions.send(&peer, msg("mirror_stop").str("reason", "no ack").build());
            return;
        }
        if flow.can_send() {
            if let Some((px, stride)) = cap.grab() {
                let rgb = scale::bgrx_to_rgb(&px, cap.w, cap.h, stride, w as usize, h as usize);
                let key = flow.want_key(now());
                if let Ok((au, is_key)) = enc.encode(&rgb, key) {
                    if !au.is_empty() {
                        let pts = (start.elapsed().as_micros() as u64).max(last_pts + 1);
                        last_pts = pts;
                        if !sessions.send_binary(&peer, mirror::frame(pts, is_key, &au)) {
                            return; // the sink is gone
                        }
                        flow.sent(pts, is_key, now());
                    }
                }
            }
        }
        if let Some(rest) = period.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
