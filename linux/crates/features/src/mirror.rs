//! This computer's screen for a `mirror_sink` (protocol.md §8.7): the request, the picture size, the frame format
//! and flow control. Pure; the app grabs, encodes and sends.

use protocol::message::{msg, Read};
use serde_json::Value;

pub const KIND_VIDEO: u8 = 0x03;
pub const FLAG_KEY: u8 = 0x01;
pub const FLAG_PARAMS: u8 = 0x02;
/// §8.7: at most this many frames beyond the last ack; tighter when the sink acks every frame (`ackEvery <= 1`).
pub const MAX_UNACKED: usize = 12;
pub const MAX_UNACKED_EACH: usize = 4;
pub const KEY_EVERY_MS: u64 = 2000;
pub const STALL_MS: u64 = 3000;
/// While the screen is static the last frame is re-sent this often, so acks keep flowing.
pub const REPEAT_MS: u64 = 100;
/// Maximum software-encoded frame rate so high-refresh sinks do not overwhelm CPU encoding.
pub const MAX_SOFT_FPS: u32 = 60;
/// Maximum binary WebSocket frame size accepted by peers (1 MiB payload + 17 B framing headroom).
pub const MAX_FRAME_BYTES: usize = 1_048_576 + 17;
/// Adaptive bitrate bounds and thresholds.
pub const MIN_BITRATE: u32 = 600_000;
pub const LAG_CUT_MS: u64 = 150;
pub const BITRATE_CUT_COOLDOWN_MS: u64 = 500;
pub const BITRATE_RAISE_EVERY_MS: u64 = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub max_w: u32,
    pub max_h: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub ack_every: u32,
    pub display_id: Option<String>,
}

/// One active display advertised in `mirror_info.displays` (§8.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayEntry {
    pub id: String,
    pub name: String,
    pub w: u32,
    pub h: u32,
}

/// `mirror_start`; `None` when the sink can't take H.264 (the only codec this computer encodes).
pub fn parse_start(m: &Value) -> Option<Request> {
    if m.t() != Some("mirror_start") {
        return None;
    }
    let codecs: Vec<&str> = m.get("codecs").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_else(|| vec!["h264"]);
    if !codecs.contains(&"h264") {
        return None;
    }
    let num = |k: &str, def: u64, lo: u64, hi: u64| m.u(k).unwrap_or(def).clamp(lo, hi) as u32;
    Some(Request {
        max_w: num("maxW", 1600, 160, 7680),
        max_h: num("maxH", 1000, 160, 4320),
        fps: num("fps", 30, 1, 120),
        bitrate: num("bitrate", 8_000_000, 250_000, 50_000_000),
        ack_every: num("ackEvery", 10, 1, 30),
        display_id: m.s("displayId").filter(|s| !s.is_empty()).map(str::to_string),
    })
}

/// Fits `src` into `max` keeping the aspect, never upscaling, even sizes (the encoder's 4:2:0 needs them).
pub fn fit(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let s = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64).min(1.0);
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    (even(src_w as f64 * s), even(src_h as f64 * s))
}

pub fn info(w: u32, h: u32, fps: u32, display_w: u32, display_h: u32, display_id: Option<&str>, displays: &[DisplayEntry]) -> Value {
    let mut b = msg("mirror_info")
        .str("codec", "h264")
        .num("w", w)
        .num("h", h)
        .num("fps", fps)
        .value("display", serde_json::json!({"w": display_w, "h": display_h}));
    if let Some(id) = display_id.filter(|s| !s.is_empty()) {
        b = b.str("displayId", id);
    }
    if displays.len() > 1 {
        let list: Vec<Value> = displays
            .iter()
            .map(|d| serde_json::json!({"id": d.id, "name": d.name, "w": d.w, "h": d.h}))
            .collect();
        b = b.value("displays", Value::Array(list));
    }
    b.build()
}

/// The video frame: `0x03 | u64 pts µs | flags | Annex-B`.
pub fn frame(pts_us: u64, key: bool, annex_b: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(10 + annex_b.len());
    f.push(KIND_VIDEO);
    f.extend_from_slice(&pts_us.to_be_bytes());
    f.push(if key { FLAG_KEY | FLAG_PARAMS } else { 0 });
    f.extend_from_slice(annex_b);
    f
}

/// Builds a video frame only if it fits within [`MAX_FRAME_BYTES`]; returns `None` when oversized.
pub fn frame_checked(pts_us: u64, key: bool, annex_b: &[u8]) -> Option<Vec<u8>> {
    if 10usize.saturating_add(annex_b.len()) > MAX_FRAME_BYTES {
        return None;
    }
    Some(frame(pts_us, key, annex_b))
}

/// §8.7 `mirror_cursor`: the cursor shapes a sink can show for its own pointer over the picture.
pub const CURSOR_SHAPES: [&str; 14] = [
    "arrow", "text", "pointer", "wait", "progress", "crosshair", "move", "not-allowed", "ew-resize", "ns-resize",
    "nwse-resize", "nesw-resize", "grab", "grabbing",
];

/// The shape for a cursor name (X11 cursor-font names and the CSS names cursor themes use); `arrow` for anything else.
pub fn cursor_shape(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "xterm" | "text" | "ibeam" | "vertical-text" => "text",
        "hand" | "hand1" | "hand2" | "pointer" | "pointing_hand" | "link" => "pointer",
        "watch" | "wait" => "wait",
        "left_ptr_watch" | "progress" | "half-busy" => "progress",
        "crosshair" | "cross" | "tcross" | "cell" => "crosshair",
        "fleur" | "move" | "all-scroll" | "size_all" => "move",
        "crossed_circle" | "not-allowed" | "forbidden" | "no-drop" | "circle" => "not-allowed",
        "sb_h_double_arrow" | "h_double_arrow" | "ew-resize" | "col-resize" | "left_side" | "right_side" | "e-resize" | "w-resize"
        | "size_hor" | "split_h" => "ew-resize",
        "sb_v_double_arrow" | "v_double_arrow" | "ns-resize" | "row-resize" | "top_side" | "bottom_side" | "n-resize" | "s-resize"
        | "size_ver" | "split_v" => "ns-resize",
        "top_left_corner" | "bottom_right_corner" | "nw-resize" | "se-resize" | "nwse-resize" | "size_fdiag" | "bd_double_arrow" => "nwse-resize",
        "top_right_corner" | "bottom_left_corner" | "ne-resize" | "sw-resize" | "nesw-resize" | "size_bdiag" | "fd_double_arrow" => "nesw-resize",
        "openhand" | "grab" => "grab",
        "closedhand" | "grabbing" | "dnd-move" => "grabbing",
        _ => "arrow",
    }
}

pub fn cursor_message(shape: &str) -> Value {
    msg("mirror_cursor").str("shape", shape).build()
}

/// Flow control and adaptive bitrate for one stream.
pub struct Flow {
    /// `(pts, sent_at_ms)` for frames currently in flight.
    unacked: Vec<(u64, u64)>,
    max_unacked: usize,
    last_ack: u64,
    last_key: Option<u64>,
    key_wanted: bool,
    bitrate: u32,
    max_bitrate: u32,
    min_bitrate: u32,
    last_cut: Option<u64>,
    last_raise: u64,
    last_lag_ms: u64,
}

impl Flow {
    pub fn new(now: u64) -> Flow {
        Self::for_stream(now, 10, 8_000_000)
    }

    pub fn with_request(now: u64, req: &Request) -> Flow {
        Self::for_stream(now, req.ack_every, req.bitrate)
    }

    pub fn for_stream(now: u64, ack_every: u32, bitrate: u32) -> Flow {
        let max_unacked = if ack_every <= 1 { MAX_UNACKED_EACH } else { MAX_UNACKED };
        let max_bitrate = bitrate.max(1);
        let min_bitrate = MIN_BITRATE.min(max_bitrate);
        Flow {
            unacked: Vec::new(),
            max_unacked,
            last_ack: now,
            last_key: None,
            key_wanted: true,
            bitrate: max_bitrate,
            max_bitrate,
            min_bitrate,
            last_cut: None,
            last_raise: now,
            last_lag_ms: 0,
        }
    }

    /// Room for another frame (drop, don't buffer, when the sink falls behind).
    pub fn can_send(&self) -> bool {
        self.unacked.len() < self.max_unacked
    }

    /// Current adaptive target bitrate in bps.
    pub fn bitrate(&self) -> u32 {
        self.bitrate
    }

    /// Latest measured ack lag in milliseconds.
    pub fn lag_ms(&self) -> u64 {
        self.last_lag_ms
    }

    /// The next frame must be a keyframe (start, `mirror_key`, or 2 s since the last).
    pub fn want_key(&self, now: u64) -> bool {
        self.key_wanted || self.last_key.is_none_or(|k| now.saturating_sub(k) >= KEY_EVERY_MS)
    }

    pub fn sent(&mut self, pts: u64, key: bool, now: u64) {
        self.unacked.push((pts, now));
        if key {
            self.last_key = Some(now);
            self.key_wanted = false;
        }
    }

    /// Records an ack for `pts` at `now` (ms). Returns `Some(new_bps)` when adaptive bitrate changed.
    pub fn on_ack(&mut self, pts: u64, now: u64) -> Option<u32> {
        let sent_at = self.unacked.iter().rev().find(|(p, _)| *p <= pts).map(|(_, t)| *t);
        self.unacked.retain(|(p, _)| *p > pts);
        self.last_ack = now;
        let sent_at = sent_at?;
        let lag_ms = now.saturating_sub(sent_at);
        self.last_lag_ms = lag_ms;

        if lag_ms > LAG_CUT_MS {
            self.last_raise = now;
            if self.last_cut.is_none_or(|c| now.saturating_sub(c) >= BITRATE_CUT_COOLDOWN_MS) {
                self.last_cut = Some(now);
                let next = ((self.bitrate as u64 * 3) / 4).max(self.min_bitrate as u64) as u32;
                if next != self.bitrate {
                    self.bitrate = next;
                    return Some(next);
                }
            }
        } else if self.bitrate < self.max_bitrate && now.saturating_sub(self.last_raise) >= BITRATE_RAISE_EVERY_MS {
            self.last_raise = now;
            let next = ((self.bitrate as u64 * 6) / 5).min(self.max_bitrate as u64) as u32;
            if next != self.bitrate {
                self.bitrate = next;
                return Some(next);
            }
        }
        None
    }

    /// Called when an encoded frame exceeded [`MAX_FRAME_BYTES`] and was dropped: forces a keyframe and trims bitrate.
    pub fn on_oversize(&mut self, now: u64) -> Option<u32> {
        self.key_wanted = true;
        self.last_raise = now;
        self.last_cut = Some(now);
        let next = ((self.bitrate as u64 * 3) / 4).max(self.min_bitrate as u64) as u32;
        if next != self.bitrate {
            self.bitrate = next;
            return Some(next);
        }
        None
    }

    pub fn on_key_request(&mut self) {
        self.key_wanted = true;
    }

    /// The sink stopped acking: stop the stream.
    pub fn stalled(&self, now: u64) -> bool {
        now.saturating_sub(self.last_ack) >= STALL_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn start_request() {
        let r = parse_start(&json!({"t":"mirror_start","codecs":["hevc","h264"],"maxW":1600,"maxH":1000,"fps":60,"bitrate":8000000,"ackEvery":1})).unwrap();
        assert_eq!(r, Request { max_w: 1600, max_h: 1000, fps: 60, bitrate: 8_000_000, ack_every: 1, display_id: None });
        let r2 = parse_start(&json!({"t":"mirror_start","codecs":["h264"],"displayId":"DP-1"})).unwrap();
        assert_eq!(r2.display_id.as_deref(), Some("DP-1"));
        let r3 = parse_start(&json!({"t":"mirror_start","codecs":["h264"],"displayId":""})).unwrap();
        assert_eq!(r3.display_id, None);
        assert!(parse_start(&json!({"t":"mirror_start","codecs":["hevc"]})).is_none(), "H.264 only");
        assert_eq!(parse_start(&json!({"t":"mirror_start","fps":500})).unwrap().fps, 120);
    }

    #[test]
    fn fitting() {
        assert_eq!(fit(3840, 2160, 1600, 1000), (1600, 900));
        assert_eq!(fit(1280, 800, 1600, 1000), (1280, 800), "never upscaled");
        assert_eq!(fit(1366, 768, 1000, 1000), (1000, 562), "even sizes");
    }

    #[test]
    fn frame_layout() {
        let f = frame(0x0102, true, &[0, 0, 0, 1, 0x67]);
        assert_eq!(&f[..10], &[3, 0, 0, 0, 0, 0, 0, 1, 2, 3]);
        assert_eq!(&f[10..], &[0, 0, 0, 1, 0x67]);
        assert_eq!(frame(5, false, &[])[9], 0);
    }

    #[test]
    fn flow_control() {
        let mut f = Flow::new(0);
        assert!(f.want_key(0), "the first frame is a keyframe");
        f.sent(1, true, 0);
        assert!(!f.want_key(100));
        for p in 2..=12 {
            f.sent(p, false, 0);
        }
        assert!(!f.can_send(), "12 in flight: drop");
        f.on_ack(6, 500);
        assert!(f.can_send());
        assert!(f.want_key(2100), "a keyframe every 2 s");
        f.on_key_request();
        assert!(f.want_key(600));
        assert!(!f.stalled(3000));
        assert!(f.stalled(3600), "no ack for 3 s");
    }

    #[test]
    fn ack_every_one_caps_in_flight_at_four() {
        let req = Request { max_w: 1600, max_h: 1000, fps: 60, bitrate: 8_000_000, ack_every: 1, display_id: None };
        let mut f = Flow::with_request(0, &req);
        for p in 1..=4 {
            assert!(f.can_send(), "room before frame {p}");
            f.sent(p, p == 1, p * 16);
        }
        assert!(!f.can_send(), "4 unacked reached when ackEvery == 1");
        f.on_ack(1, 80);
        assert!(f.can_send(), "ack frees one slot");
    }

    #[test]
    fn adaptive_bitrate_cuts_on_lag_and_recovers_when_healthy() {
        let mut f = Flow::for_stream(0, 1, 4_000_000);
        // High lag (> 150 ms) cuts bitrate by 25%: 4_000_000 -> 3_000_000.
        f.sent(1, true, 0);
        assert_eq!(f.on_ack(1, 200), Some(3_000_000));
        assert_eq!(f.lag_ms(), 200);
        assert_eq!(f.bitrate(), 3_000_000);

        // Cooldown (500 ms): another high-lag ack 300 ms later must not cut again.
        f.sent(2, false, 300);
        assert_eq!(f.on_ack(2, 500), None);
        assert_eq!(f.bitrate(), 3_000_000);

        // After cooldown (>= 500 ms since 200 ms -> at 800 ms), high lag cuts again: 3_000_000 -> 2_250_000.
        f.sent(3, false, 600);
        assert_eq!(f.on_ack(3, 800), Some(2_250_000));

        // Healthy acks recover +20% every 2 s: 800 + 2000 = 2800 -> 2_700_000.
        f.sent(4, false, 2750);
        assert_eq!(f.on_ack(4, 2800), Some(2_700_000));
        // Too soon for next raise (only 1 s later).
        f.sent(5, false, 3750);
        assert_eq!(f.on_ack(5, 3800), None);
        // Next 2 s window (4800 ms): 2_700_000 * 6 / 5 = 3_240_000.
        f.sent(6, false, 4750);
        assert_eq!(f.on_ack(6, 4800), Some(3_240_000));

        // Floor check: repeated high-lag cuts never go below MIN_BITRATE (600_000).
        let mut t = 6000;
        for i in 10..40u64 {
            f.sent(i, false, t);
            t += 600;
            f.on_ack(i, t);
        }
        assert_eq!(f.bitrate(), MIN_BITRATE);
    }

    #[test]
    fn max_frame_size_guard() {
        let ok = vec![0u8; MAX_FRAME_BYTES - 10];
        assert!(frame_checked(1, true, &ok).is_some(), "exact limit fits");
        let too_big = vec![0u8; MAX_FRAME_BYTES - 9];
        assert!(frame_checked(2, true, &too_big).is_none(), "1 byte over limit is rejected");
    }

    #[test]
    fn cursor_shapes() {
        assert_eq!(cursor_shape("xterm"), "text");
        assert_eq!(cursor_shape("hand2"), "pointer");
        assert_eq!(cursor_shape("left_side"), "ew-resize");
        assert_eq!(cursor_shape("bottom_right_corner"), "nwse-resize");
        assert_eq!(cursor_shape("top_right_corner"), "nesw-resize");
        assert_eq!(cursor_shape("fleur"), "move");
        assert_eq!(cursor_shape("left_ptr"), "arrow");
        assert_eq!(cursor_shape(""), "arrow");
        for s in CURSOR_SHAPES {
            assert_eq!(cursor_shape(s), s, "every shape name maps to itself");
        }
        assert_eq!(cursor_message("text").to_string(), r#"{"t":"mirror_cursor","shape":"text"}"#);
    }

    #[test]
    fn info_message() {
        assert_eq!(info(1600, 900, 30, 3840, 2160, None, &[]).to_string(), r#"{"t":"mirror_info","codec":"h264","w":1600,"h":900,"fps":30,"display":{"w":3840,"h":2160}}"#);
        let single = [DisplayEntry { id: "DP-1".into(), name: "DP-1".into(), w: 1920, h: 1080 }];
        let m1 = info(1600, 900, 30, 1920, 1080, Some("DP-1"), &single);
        assert_eq!(m1["displayId"], "DP-1");
        assert!(m1.get("displays").is_none(), "displays omitted when <= 1");
        let multi = [
            DisplayEntry { id: "DP-1".into(), name: "DP-1".into(), w: 1920, h: 1080 },
            DisplayEntry { id: "HDMI-1".into(), name: "HDMI-1".into(), w: 3840, h: 2160 },
        ];
        let m2 = info(1600, 900, 60, 3840, 2160, Some("HDMI-1"), &multi);
        assert_eq!(m2["displayId"], "HDMI-1");
        assert_eq!(m2["displays"].as_array().unwrap().len(), 2);
        assert_eq!(m2["displays"][1]["id"], "HDMI-1");
    }
}
