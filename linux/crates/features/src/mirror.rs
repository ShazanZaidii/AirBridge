//! This computer's screen for a `mirror_sink` (protocol.md §8.7): the request, the picture size, the frame format
//! and flow control. Pure; the app grabs, encodes and sends.

use protocol::message::{msg, Read};
use serde_json::Value;

pub const KIND_VIDEO: u8 = 0x03;
pub const FLAG_KEY: u8 = 0x01;
pub const FLAG_PARAMS: u8 = 0x02;
/// §8.7: at most this many frames beyond the last ack; a keyframe at least every 2 s; stop after 3 s without acks.
pub const MAX_UNACKED: usize = 12;
pub const KEY_EVERY_MS: u64 = 2000;
pub const STALL_MS: u64 = 3000;
/// While the screen is static the last frame is re-sent this often, so acks keep flowing.
pub const REPEAT_MS: u64 = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub max_w: u32,
    pub max_h: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub ack_every: u32,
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
    })
}

/// Fits `src` into `max` keeping the aspect, never upscaling, even sizes (the encoder's 4:2:0 needs them).
pub fn fit(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let s = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64).min(1.0);
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    (even(src_w as f64 * s), even(src_h as f64 * s))
}

pub fn info(w: u32, h: u32, fps: u32, display_w: u32, display_h: u32) -> Value {
    msg("mirror_info")
        .str("codec", "h264")
        .num("w", w)
        .num("h", h)
        .num("fps", fps)
        .value("display", serde_json::json!({"w": display_w, "h": display_h}))
        .build()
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

/// Flow control for one stream.
pub struct Flow {
    unacked: Vec<u64>,
    last_ack: u64,
    last_key: Option<u64>,
    key_wanted: bool,
}

impl Flow {
    pub fn new(now: u64) -> Flow {
        Flow { unacked: Vec::new(), last_ack: now, last_key: None, key_wanted: true }
    }
    /// Room for another frame (drop, don't buffer, when the sink falls behind).
    pub fn can_send(&self) -> bool {
        self.unacked.len() < MAX_UNACKED
    }
    /// The next frame must be a keyframe (start, `mirror_key`, or 2 s since the last).
    pub fn want_key(&self, now: u64) -> bool {
        self.key_wanted || self.last_key.is_none_or(|k| now.saturating_sub(k) >= KEY_EVERY_MS)
    }
    pub fn sent(&mut self, pts: u64, key: bool, now: u64) {
        self.unacked.push(pts);
        if key {
            self.last_key = Some(now);
            self.key_wanted = false;
        }
    }
    pub fn on_ack(&mut self, pts: u64, now: u64) {
        self.unacked.retain(|p| *p > pts);
        self.last_ack = now;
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
        assert_eq!(r, Request { max_w: 1600, max_h: 1000, fps: 60, bitrate: 8_000_000, ack_every: 1 });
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
        assert_eq!(info(1600, 900, 30, 3840, 2160).to_string(), r#"{"t":"mirror_info","codec":"h264","w":1600,"h":900,"fps":30,"display":{"w":3840,"h":2160}}"#);
    }
}
