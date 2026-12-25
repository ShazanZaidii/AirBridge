//! Showing another device's screen here (this computer as `mirror_sink`, protocol.md §8.7): the request, the frames
//! that arrive, the acks, and what the window shows (waiting, streaming, stopped and why). Pure; the app decodes and
//! draws.

use protocol::message::{msg, Read};
use serde_json::Value;

use crate::mirror::{FLAG_KEY, KIND_VIDEO};

/// One display reported by a multi-display `mirror_source` (§8.7 `mirror_info.displays`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub w: u32,
    pub h: u32,
}

/// `mirror_start` for a window of `max_w × max_h` pixels at `fps` pictures a second (see [`crate::quality`]): H.264, an
/// ack for every frame (so the source keeps the picture live on a slow link). Optionally targets `display_id`.
pub fn start(max_w: u32, max_h: u32, fps: u32, display_id: Option<&str>) -> Value {
    let mut b = msg("mirror_start")
        .value("codecs", serde_json::json!(["h264"]))
        .num("maxW", max_w)
        .num("maxH", max_h)
        .num("fps", fps)
        .num("bitrate", crate::quality::bitrate(max_w, max_h, fps))
        .num("ackEvery", 1);
    if let Some(id) = display_id.filter(|s| !s.is_empty()) {
        b = b.str("displayId", id);
    }
    b.build()
}

pub fn ack(pts: u64) -> Value {
    msg("mirror_ack").num("pts", pts).build()
}

pub fn want_key() -> Value {
    msg("mirror_key").build()
}

pub fn stop() -> Value {
    msg("mirror_stop").build()
}

/// One video frame from the source.
#[derive(Debug, PartialEq)]
pub struct Frame<'a> {
    pub pts: u64,
    pub key: bool,
    pub annex_b: &'a [u8],
}

pub fn parse_frame(f: &[u8]) -> Option<Frame<'_>> {
    if f.len() < 10 || f[0] != KIND_VIDEO {
        return None;
    }
    let pts = u64::from_be_bytes(f[1..9].try_into().ok()?);
    Some(Frame { pts, key: f[9] & FLAG_KEY != 0, annex_b: &f[10..] })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Connecting,
    /// The phone is asking its user (`mirror_wait`).
    Waiting,
    Streaming,
    Stopped(String),
}

/// What the viewer window shows.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub phase: Phase,
    /// Stream size and the source's screen in pixels.
    pub w: u32,
    pub h: u32,
    pub display_w: u32,
    pub display_h: u32,
    /// `mirror_state` (phones): takes input, can type, is locked. Computers take input from the start.
    pub control: bool,
    pub typing: bool,
    pub locked: bool,
    /// `mirror_cursor`: the source's cursor shape, for this computer's own pointer over the picture.
    pub cursor: String,
    /// Multi-display source (§8.7): active displays when >1, the display currently streamed, and the user's chosen id.
    pub displays: Vec<DisplayInfo>,
    pub display_id: Option<String>,
    pub requested_display_id: Option<String>,
}

impl View {
    pub fn new(computer: bool) -> View {
        View {
            phase: Phase::Connecting,
            w: 0,
            h: 0,
            display_w: 0,
            display_h: 0,
            control: computer,
            typing: computer,
            locked: false,
            cursor: "arrow".into(),
            displays: Vec::new(),
            display_id: None,
            requested_display_id: None,
        }
    }

    /// Selects a display to request in subsequent `mirror_start` messages.
    pub fn select_display(&mut self, id: Option<String>) {
        self.requested_display_id = id.filter(|s| !s.is_empty());
    }

    /// The display id to repeat in `mirror_start` across resizes and quality changes.
    pub fn target_display_id(&self) -> Option<&str> {
        self.requested_display_id.as_deref().or(self.display_id.as_deref())
    }

    /// A message from the source. `device` names it in messages ("the phone" or a computer's name).
    pub fn apply(&mut self, m: &Value, device: &str) {
        match m.t() {
            Some("mirror_wait") => self.phase = Phase::Waiting,
            Some("mirror_info") => {
                let (w, h) = (m.u("w").unwrap_or(0) as u32, m.u("h").unwrap_or(0) as u32);
                if w == 0 || h == 0 {
                    return;
                }
                self.w = w;
                self.h = h;
                let d = m.get("display");
                self.display_w = d.and_then(|d| d.u("w")).map_or(w, |v| v as u32);
                self.display_h = d.and_then(|d| d.u("h")).map_or(h, |v| v as u32);
                let parsed_displays: Vec<DisplayInfo> = m
                    .get("displays")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let id = item.s("id")?.trim();
                                if id.is_empty() {
                                    return None;
                                }
                                let name = item.s("name").map(str::trim).filter(|s| !s.is_empty()).unwrap_or(id);
                                let dw = item.u("w").unwrap_or(0) as u32;
                                let dh = item.u("h").unwrap_or(0) as u32;
                                Some(DisplayInfo { id: id.into(), name: name.into(), w: dw, h: dh })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.displays = if parsed_displays.len() > 1 { parsed_displays } else { Vec::new() };
                self.display_id = m.s("displayId").filter(|s| !s.is_empty()).map(str::to_string);
                // Clear requested_display_id if that display is no longer present (unplugged).
                if let Some(req) = self.requested_display_id.as_deref() {
                    let present = if !self.displays.is_empty() {
                        self.displays.iter().any(|d| d.id == req)
                    } else {
                        self.display_id.as_deref() == Some(req)
                    };
                    if !present {
                        self.requested_display_id = None;
                    }
                }
                self.phase = Phase::Streaming;
            }
            Some("mirror_state") => {
                if let Some(v) = m.b("control") {
                    self.control = v;
                }
                if let Some(v) = m.b("typing") {
                    self.typing = v;
                }
                if let Some(v) = m.b("locked") {
                    self.locked = v;
                }
            }
            Some("mirror_cursor") => {
                if let Some(s) = m.s("shape").filter(|s| s.len() <= 32) {
                    self.cursor = s.into();
                }
            }
            Some("mirror_stop") => {
                if !matches!(self.phase, Phase::Stopped(_)) {
                    self.phase = Phase::Stopped(stop_text(m.s("reason"), device));
                }
            }
            Some("error") if m.s("code").is_some_and(|c| c.starts_with("mirror_")) => {
                self.phase = Phase::Stopped(error_text(m.s("code").unwrap_or(""), m.s("reason"), device));
            }
            _ => {}
        }
    }

    /// The session ended.
    pub fn gone(&mut self, device: &str) {
        self.phase = Phase::Stopped(format!("{} disconnected", cap(device)));
    }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn stop_text(reason: Option<&str>, device: &str) -> String {
    match reason {
        Some("user") => format!("Stopped on {device}"),
        Some("locked") => format!("{} is locked", cap(device)),
        Some("replaced") => format!("Another computer is showing {device}"),
        Some("no ack") => "The connection was too slow".into(),
        _ => "Stopped".into(),
    }
}

fn error_text(code: &str, reason: Option<&str>, device: &str) -> String {
    match code {
        "mirror_permission" if reason == Some("timeout") => format!("Nobody allowed it on {device}"),
        "mirror_permission" => format!("Not allowed on {device}"),
        "mirror_codec" => format!("{} can't encode video for this computer", cap(device)),
        _ => format!("{} stopped sharing its screen", cap(device)),
    }
}

/// Smooth playback without source timestamps (like the Mac's): pictures are shown one refresh apart even when Wi-Fi
/// delivers them in bursts, at most about one frame after they arrive; a growing backlog (a long stall) starts over at
/// the newest picture. Times in seconds on one clock.
#[derive(Debug, Clone)]
pub struct Pacer {
    pub interval: f64,
    pub delay: f64,
    last: f64,
}

impl Default for Pacer {
    fn default() -> Pacer {
        Pacer { interval: 1.0 / 60.0, delay: 1.0 / 60.0, last: f64::NEG_INFINITY }
    }
}

impl Pacer {
    /// The source said how many pictures a second it sends (`mirror_info.fps`): one turn is that long.
    pub fn set_fps(&mut self, fps: u32) {
        self.interval = 1.0 / fps.clamp(10, 120) as f64;
        self.delay = self.interval;
    }

    /// When to show a picture that arrived at `arrival`.
    pub fn show_at(&mut self, arrival: f64) -> f64 {
        let mut t = (arrival + self.delay * 0.25).max(self.last + self.interval * 0.9);
        if t - arrival > self.delay + 2.0 * self.interval {
            t = arrival + self.delay * 0.25; // backlog: catch up
        }
        self.last = t;
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn frames_parse() {
        let f = crate::mirror::frame(123_456, true, &[0, 0, 0, 1, 0x67]);
        assert_eq!(parse_frame(&f), Some(Frame { pts: 123_456, key: true, annex_b: &[0, 0, 0, 1, 0x67] }));
        assert_eq!(parse_frame(&[0x02, 0, 0]), None);
    }

    #[test]
    fn a_phone_session() {
        let mut v = View::new(false);
        assert!(!v.control, "a phone says whether it takes input");
        v.apply(&json!({"t":"mirror_wait","reason":"consent"}), "the phone");
        assert_eq!(v.phase, Phase::Waiting);
        v.apply(&json!({"t":"mirror_info","codec":"h264","w":1080,"h":2400,"display":{"w":1080,"h":2400}}), "the phone");
        assert_eq!((v.phase.clone(), v.w, v.display_h), (Phase::Streaming, 1080, 2400));
        v.apply(&json!({"t":"mirror_state","control":true,"locked":false}), "the phone");
        assert!(v.control);
        v.apply(&json!({"t":"mirror_stop","reason":"locked"}), "the phone");
        assert_eq!(v.phase, Phase::Stopped("The phone is locked".into()));
    }

    #[test]
    fn a_computer_session_names_it() {
        let mut v = View::new(true);
        assert!(v.control);
        v.apply(&json!({"t":"mirror_cursor","shape":"text"}), "Office PC");
        assert_eq!(v.cursor, "text");
        v.apply(&json!({"t":"error","code":"mirror_permission"}), "Office PC");
        assert_eq!(v.phase, Phase::Stopped("Not allowed on Office PC".into()));
        let mut w = View::new(true);
        w.gone("Office PC");
        assert_eq!(w.phase, Phase::Stopped("Office PC disconnected".into()));
    }

    #[test]
    fn requests() {
        assert_eq!(start(1920, 1080, 60, None).to_string(), r#"{"t":"mirror_start","codecs":["h264"],"maxW":1920,"maxH":1080,"fps":60,"bitrate":30000000,"ackEvery":1}"#);
        assert!(start(1920, 1080, 120, None).to_string().contains(r#""fps":120,"bitrate":60000000"#));
        assert!(start(1920, 1080, 60, Some("DP-2")).to_string().contains(r#""displayId":"DP-2""#));
        assert!(!start(1920, 1080, 60, Some("")).to_string().contains("displayId"));
        assert_eq!(ack(5).to_string(), r#"{"t":"mirror_ack","pts":5}"#);
    }

    #[test]
    fn multi_display_parsing_persistence_and_unplug() {
        let mut v = View::new(true);
        v.select_display(Some("HDMI-1".into()));
        assert_eq!(v.target_display_id(), Some("HDMI-1"));
        v.apply(
            &json!({
                "t": "mirror_info",
                "codec": "h264",
                "w": 1920,
                "h": 1080,
                "fps": 60,
                "display": {"w": 3840, "h": 2160},
                "displayId": "HDMI-1",
                "displays": [
                    {"id": "DP-1", "name": "DP-1", "w": 1920, "h": 1080},
                    {"id": "HDMI-1", "name": "HDMI-1", "w": 3840, "h": 2160}
                ]
            }),
            "Desk PC",
        );
        assert_eq!(v.displays.len(), 2);
        assert_eq!(v.display_id.as_deref(), Some("HDMI-1"));
        assert_eq!(v.requested_display_id.as_deref(), Some("HDMI-1"));
        // HDMI-1 unplugged -> source falls back to single display DP-1.
        v.apply(
            &json!({
                "t": "mirror_info",
                "codec": "h264",
                "w": 1920,
                "h": 1080,
                "fps": 60,
                "display": {"w": 1920, "h": 1080},
                "displayId": "DP-1"
            }),
            "Desk PC",
        );
        assert!(v.displays.is_empty());
        assert_eq!(v.display_id.as_deref(), Some("DP-1"));
        assert_eq!(v.requested_display_id, None, "unplugged display cleared");
        assert_eq!(v.target_display_id(), Some("DP-1"));
    }

    #[test]
    fn a_burst_is_spread_one_refresh_apart() {
        let mut p = Pacer::default();
        let i = 1.0 / 60.0;
        let t: Vec<f64> = (0..3).map(|_| p.show_at(1.0)).collect();
        assert!((t[1] - t[0] - i * 0.9).abs() < 1e-9 && (t[2] - t[1] - i * 0.9).abs() < 1e-9);
        assert!(t[2] - 1.0 < i * 2.5, "at most about two frames late");
    }

    #[test]
    fn steady_frames_keep_their_rhythm_and_a_backlog_catches_up() {
        let mut p = Pacer::default();
        let i = 1.0 / 60.0;
        let a = p.show_at(0.0);
        let b = p.show_at(i);
        assert!((b - a - i).abs() < 1e-9, "on time frames are shown as they come");
        for _ in 0..10 {
            p.show_at(2.0); // ten at once: the later ones would wait too long
        }
        let late = p.show_at(2.0);
        assert!(late - 2.0 <= p.delay + 2.0 * i);
    }
}
