//! Pro mirroring (protocol.md §8.9): showing and driving an Android phone through its own Wireless debugging (adb) and
//! the scrcpy server, without the phone's screen-share consent. The pure parts, the same as the Mac's: the scrcpy wire
//! format pinned to the bundled server, reading adb's answers, the phone's mDNS service names, and turning the mirror
//! window's input (`ptr_abs`, `ptr_btn`, `ptr_scroll`, `key`, `action`) into scrcpy control messages.

use protocol::message::Read;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const VERSION: &str = "5.0.1";
/// Where the server lives on the phone (our own name, so another scrcpy install never runs our copy).
pub const DEVICE_PATH: &str = "/data/local/tmp/airbridge-scrcpy-server-5.0.1.jar";
pub const DEVICE_NAME_LEN: usize = 64;
pub const HEADER: usize = 12;
pub const MAX_PACKET: usize = 32 << 20;
pub const CODEC_H264: u32 = 0x6832_3634;

/// `localabstract:` socket the server listens on in forward mode.
pub fn socket_name(scid: u32) -> String {
    format!("scrcpy_{:08x}", scid & 0x7FFF_FFFF)
}

/// The `adb shell` command line that starts the server.
pub fn server_command(scid: u32, max_size: u32, bit_rate: u32, max_fps: u32) -> String {
    server_command_with_clipboard(scid, max_size, bit_rate, max_fps, true)
}

/// The `adb shell` command line that starts the server, with optional clipboard autosync.
pub fn server_command_with_clipboard(scid: u32, max_size: u32, bit_rate: u32, max_fps: u32, clipboard_autosync: bool) -> String {
    let args = [
        format!("scid={:08x}", scid & 0x7FFF_FFFF),
        "log_level=info".into(),
        "tunnel_forward=true".into(),
        "video=true".into(),
        "audio=false".into(),
        "control=true".into(),
        "video_codec=h264".into(),
        format!("max_size={max_size}"),
        format!("video_bit_rate={bit_rate}"),
        format!("max_fps={max_fps}"),
        "stay_awake=true".into(),
        format!("clipboard_autosync={}", if clipboard_autosync { "true" } else { "false" }),
        "power_off_on_close=false".into(),
        "downsize_on_error=true".into(),
        "cleanup=true".into(),
        "power_on=true".into(),
        "send_device_meta=true".into(),
        "send_frame_meta=true".into(),
        "send_dummy_byte=true".into(),
        "send_stream_meta=true".into(),
    ];
    format!("CLASSPATH={DEVICE_PATH} app_process / com.genymobile.scrcpy.Server {VERSION} {}", args.join(" "))
}

fn be32(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn be64(b: &[u8], i: usize) -> u64 {
    ((be32(b, i) as u64) << 32) | be32(b, i + 4) as u64
}

/// The 4 bytes that start the video stream: a codec, or 0 (disabled) / 1 (configuration error).
#[derive(Debug, PartialEq)]
pub enum StreamStart {
    Codec(u32),
    Disabled,
    Error,
}
pub fn stream_start(v: u32) -> StreamStart {
    match v {
        0 => StreamStart::Disabled,
        1 => StreamStart::Error,
        c => StreamStart::Codec(c),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Header {
    /// A new capture session (start, rotation): the frame size from now on.
    Session { w: u32, h: u32 },
    /// `size` bytes of Annex-B follow; `config` = SPS/PPS to prepend to the next packet.
    Media { pts: u64, config: bool, key: bool, size: usize },
}

pub fn parse_header(b: &[u8]) -> Option<Header> {
    if b.len() < HEADER {
        return None;
    }
    if b[0] & 0x80 != 0 {
        return Some(Header::Session { w: be32(b, 4), h: be32(b, 8) });
    }
    let v = be64(b, 0);
    let config = v & (1 << 62) != 0;
    Some(Header::Media { pts: if config { 0 } else { v & ((1 << 61) - 1) }, config, key: v & (1 << 61) != 0, size: be32(b, 8) as usize })
}

/// Video packets → decodable access units (a config packet is held and prepended to the next one).
#[derive(Default)]
pub struct Assembler {
    config: Option<Vec<u8>>,
}

#[derive(Debug, PartialEq)]
pub enum Unit {
    Session { w: u32, h: u32 },
    Frame { data: Vec<u8>, pts: u64, key: bool },
    None,
}

impl Assembler {
    pub fn packet(&mut self, h: &Header, payload: Vec<u8>) -> Unit {
        match *h {
            Header::Session { w, h } if w > 0 && h > 0 => Unit::Session { w, h },
            Header::Session { .. } => Unit::None,
            Header::Media { config: true, .. } => {
                self.config = Some(payload);
                Unit::None
            }
            Header::Media { pts, key, .. } => match self.config.take() {
                Some(mut c) => {
                    c.extend_from_slice(&payload);
                    Unit::Frame { data: c, pts, key }
                }
                None => Unit::Frame { data: payload, pts, key },
            },
        }
    }
}

pub const KEY_DOWN: u8 = 0;
pub const KEY_UP: u8 = 1;
pub const MOTION_DOWN: u8 = 0;
pub const MOTION_UP: u8 = 1;
pub const MOTION_MOVE: u8 = 2;
pub const POINTER_FINGER: u64 = u64::MAX - 1;
const INJECT_TEXT_MAX: usize = 300;
const MESSAGE_MAX: usize = 1 << 18;

/// A control message (computer → phone), serialized exactly as scrcpy's `sc_control_msg_serialize`.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Keycode { action: u8, keycode: u32, repeat: u32, meta: u32 },
    Text(String),
    Touch { action: u8, x: i32, y: i32, w: u16, h: u16, pressure: f32 },
    Scroll { x: i32, y: i32, w: u16, h: u16, hs: f32, vs: f32 },
    BackOrScreenOn(u8),
    ExpandNotifications,
    ExpandSettings,
    /// 0 none, 1 copy, 2 cut.
    GetClipboard(u8),
    SetClipboard { seq: u64, text: String, paste: bool },
    DisplayPower(bool),
    Rotate,
    ResetVideo,
}

fn put_string(d: &mut Vec<u8>, s: &str, max: usize) {
    let u = s.as_bytes();
    let mut len = u.len().min(max);
    if len < u.len() {
        while len > 0 && (u[len] & 0xC0) == 0x80 {
            len -= 1;
        }
    }
    d.extend_from_slice(&(len as u32).to_be_bytes());
    d.extend_from_slice(&u[..len]);
}

fn u16fp(f: f32) -> u16 {
    let u = (f.clamp(0.0, 1.0) * 65536.0) as u32;
    if u >= 0xFFFF { 0xFFFF } else { u as u16 }
}
fn i16fp(f: f32) -> i16 {
    let i = (f.clamp(-1.0, 1.0) * 32768.0) as i32;
    if i >= 0x7FFF { 0x7FFF } else { i as i16 }
}

impl Control {
    pub fn bytes(&self) -> Vec<u8> {
        let mut d = Vec::new();
        match self {
            Control::Keycode { action, keycode, repeat, meta } => {
                d.push(0);
                d.push(*action);
                for v in [keycode, repeat, meta] {
                    d.extend_from_slice(&v.to_be_bytes());
                }
            }
            Control::Text(s) => {
                d.push(1);
                put_string(&mut d, s, INJECT_TEXT_MAX);
            }
            Control::Touch { action, x, y, w, h, pressure } => {
                d.push(2);
                d.push(*action);
                d.extend_from_slice(&POINTER_FINGER.to_be_bytes());
                d.extend_from_slice(&x.to_be_bytes());
                d.extend_from_slice(&y.to_be_bytes());
                d.extend_from_slice(&w.to_be_bytes());
                d.extend_from_slice(&h.to_be_bytes());
                d.extend_from_slice(&u16fp(*pressure).to_be_bytes());
                d.extend_from_slice(&0u32.to_be_bytes()); // action button
                d.extend_from_slice(&0u32.to_be_bytes()); // buttons
            }
            Control::Scroll { x, y, w, h, hs, vs } => {
                d.push(3);
                d.extend_from_slice(&x.to_be_bytes());
                d.extend_from_slice(&y.to_be_bytes());
                d.extend_from_slice(&w.to_be_bytes());
                d.extend_from_slice(&h.to_be_bytes());
                d.extend_from_slice(&i16fp((hs / 16.0).clamp(-1.0, 1.0)).to_be_bytes());
                d.extend_from_slice(&i16fp((vs / 16.0).clamp(-1.0, 1.0)).to_be_bytes());
                d.extend_from_slice(&0u32.to_be_bytes());
            }
            Control::BackOrScreenOn(a) => {
                d.push(4);
                d.push(*a);
            }
            Control::ExpandNotifications => d.push(5),
            Control::ExpandSettings => d.push(6),
            Control::GetClipboard(k) => {
                d.push(8);
                d.push(*k);
            }
            Control::SetClipboard { seq, text, paste } => {
                d.push(9);
                d.extend_from_slice(&seq.to_be_bytes());
                d.push(*paste as u8);
                put_string(&mut d, text, MESSAGE_MAX - 14);
            }
            Control::DisplayPower(on) => {
                d.push(10);
                d.push(*on as u8);
            }
            Control::Rotate => d.push(11),
            Control::ResetVideo => d.push(17),
        }
        d
    }
}

/// Device messages (phone → computer, control socket): only the clipboard matters here.
#[derive(Default)]
pub struct DeviceMessages {
    buf: Vec<u8>,
    pub failed: bool,
}

impl DeviceMessages {
    /// Feed what arrived; the phone's clipboard texts that are now complete.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        if self.failed {
            return out;
        }
        self.buf.extend_from_slice(chunk);
        loop {
            let b = &self.buf;
            let Some(&t) = b.first() else { break };
            let used = match t {
                0 if b.len() >= 5 => {
                    let len = be32(b, 1) as usize;
                    if len > MESSAGE_MAX {
                        self.failed = true;
                        break;
                    }
                    if b.len() < 5 + len {
                        break;
                    }
                    out.push(String::from_utf8_lossy(&b[5..5 + len]).into_owned());
                    5 + len
                }
                1 if b.len() >= 9 => 9,
                2 if b.len() >= 5 => {
                    let len = u16::from_be_bytes([b[3], b[4]]) as usize;
                    if b.len() < 5 + len {
                        break;
                    }
                    5 + len
                }
                0..=2 => break,
                _ => {
                    self.failed = true;
                    break;
                }
            };
            self.buf.drain(..used);
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------- adb's answers

/// Why Pro mirroring can't go on, each with a plain sentence.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    NotSetUp,
    WirelessDebuggingOff,
    NotOnNetwork,
    WrongCode,
    PairingFailed(String),
    NotPaired,
    Unauthorized,
    Offline,
    ServerMismatch,
    ServerFailed(String),
    AdbMissing,
    Timeout,
    StreamEnded,
    Other(String),
}

impl Fail {
    pub fn message(&self, phone: &str) -> String {
        match self {
            Fail::NotSetUp => format!("Pro mirroring isn't set up for {phone} yet. Choose Set Up Pro Mirroring."),
            Fail::WirelessDebuggingOff => format!("Wireless debugging is off on {phone}. Turn it on in Developer options, then try again."),
            Fail::NotOnNetwork => format!("{phone} isn't on this Wi-Fi. Join the same network as this computer, then try again."),
            Fail::WrongCode => "That code didn't work. Check the 6 digits on the phone and enter them again.".into(),
            Fail::PairingFailed(d) if d.is_empty() => "Pairing didn't finish. Open the pairing code again on the phone and retry.".into(),
            Fail::PairingFailed(d) => format!("Pairing didn't finish ({d}). Open the pairing code again on the phone and retry."),
            Fail::NotPaired => format!("{phone} no longer trusts this computer. Set up Pro mirroring again to pair."),
            Fail::Unauthorized => format!("{phone} hasn't allowed this computer yet. Check the phone for a prompt, or pair again."),
            Fail::Offline => format!("{phone} stopped answering. Toggle Wireless debugging off and on, then try again."),
            Fail::ServerMismatch => format!("The mirroring helper on {phone} is out of date. Try again to replace it."),
            Fail::ServerFailed(d) if d.is_empty() => format!("{phone} couldn't start screen capture. Try again."),
            Fail::ServerFailed(d) => format!("{phone} couldn't start screen capture ({d}). Try again."),
            Fail::AdbMissing => "Pro mirroring needs adb. Install it (the adb or android-tools package), or download it in the setup.".into(),
            Fail::Timeout => format!("{phone} took too long to answer. Check Wi-Fi, then try again."),
            Fail::StreamEnded => format!("The connection to {phone} ended. Try again."),
            Fail::Other(d) => d.clone(),
        }
    }

    /// Worth falling back to normal mirroring quietly (the phone just isn't reachable over adb now).
    pub fn can_fall_back(&self) -> bool {
        matches!(self, Fail::WirelessDebuggingOff | Fail::NotOnNetwork | Fail::Timeout | Fail::Offline | Fail::NotPaired | Fail::Unauthorized | Fail::NotSetUp | Fail::AdbMissing)
    }
}

pub fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

pub fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// `adb pair` → paired (with the guid, from which the serial comes) or why not.
pub fn parse_pair(out: &str) -> Result<Option<String>, Fail> {
    let s = out.to_lowercase();
    if s.contains("successfully paired") {
        let guid = out.split("[guid=").nth(1).and_then(|r| r.split(']').next()).map(str::to_string);
        return Ok(guid);
    }
    if s.contains("wrong password") {
        return Err(Fail::WrongCode);
    }
    if s.contains("connection refused") || s.contains("no route") || s.contains("timed out") {
        return Err(Fail::PairingFailed("the phone closed the pairing screen".into()));
    }
    Err(Fail::PairingFailed(first_line(out)))
}

pub fn parse_connect(out: &str) -> Result<(), Fail> {
    let s = out.to_lowercase();
    if s.contains("connected to") && !s.contains("failed") && !s.contains("cannot") {
        return Ok(());
    }
    Err(if s.contains("failed to authenticate") || s.contains("unauthorized") {
        Fail::NotPaired
    } else if s.contains("connection refused") {
        Fail::WirelessDebuggingOff
    } else if s.contains("no route") || s.contains("host is down") || s.contains("network is unreachable") {
        Fail::NotOnNetwork
    } else if s.contains("timed out") {
        Fail::Timeout
    } else {
        Fail::Other(first_line(out))
    })
}

pub fn parse_state(out: &str) -> Option<Fail> {
    let s = out.trim().to_lowercase();
    if s == "device" {
        return None;
    }
    Some(if s.contains("unauthorized") {
        Fail::Unauthorized
    } else if s.contains("offline") || s.contains("not found") {
        Fail::Offline
    } else {
        Fail::Other(first_line(out))
    })
}

/// A server output line that means it won't stream.
pub fn server_failure(line: &str) -> Option<Fail> {
    if line.contains("does not match the client") || line.contains("ClassNotFoundException") || line.contains("Unable to open zip") || line.contains("No such file") {
        return Some(Fail::ServerMismatch);
    }
    line.split("ERROR:").nth(1).map(|d| Fail::ServerFailed(d.trim().chars().take(120).collect()))
}

/// One adb mDNS service (`adb mdns services`): the instance name (`adb-<serial>-<random>`), the kind, where it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    pub name: String,
    pub pairing: bool,
    pub host: String,
    pub port: u16,
}

impl Service {
    pub fn serial(&self) -> Option<String> {
        serial_of(&self.name)
    }
}

/// "adb-R5CR10ABCDE-qqLBvB" → "R5CR10ABCDE".
pub fn serial_of(name: &str) -> Option<String> {
    let rest = name.strip_prefix("adb-")?;
    let s = match rest.rfind('-') {
        Some(i) => &rest[..i],
        None => rest,
    };
    (!s.is_empty()).then(|| s.to_string())
}

/// `adb mdns services`: "adb-R5C…-qqL  _adb-tls-connect._tcp  192.168.1.5:37123" lines (tab separated).
pub fn parse_mdns(out: &str) -> Vec<Service> {
    out.lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split_whitespace().collect();
            if parts.len() < 3 {
                return None;
            }
            let pairing = parts[1].contains("_adb-tls-pairing");
            if !pairing && !parts[1].contains("_adb-tls-connect") {
                return None;
            }
            let (h, p) = parts[2].rsplit_once(':')?;
            Some(Service { name: parts[0].into(), pairing, host: h.trim_matches(['[', ']']).into(), port: p.parse().ok()? })
        })
        .collect()
}

/// Which advertised service is the phone: the saved serial, then its IP as AirBridge knows it, then the only one (setup).
pub fn match_service<'a>(list: &'a [Service], serial: Option<&str>, ip: Option<&str>, allow_single: bool) -> Option<&'a Service> {
    serial
        .and_then(|s| list.iter().find(|x| x.serial().as_deref() == Some(s)))
        .or_else(|| ip.and_then(|ip| list.iter().find(|x| x.host == ip)))
        .or_else(|| (allow_single && list.len() == 1).then(|| &list[0]))
}

/// `wm size; wm density` → (width, height, density), an override winning.
pub fn parse_wm(s: &str) -> (u32, u32, u32) {
    let (mut w, mut h, mut d, mut ow, mut oh, mut od) = (0, 0, 0, 0, 0, 0);
    for line in s.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim().to_lowercase(), v.trim());
        if k.ends_with("size") {
            if let Some((a, b)) = v.split_once('x') {
                if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
                    if k.starts_with("override") {
                        (ow, oh) = (a, b);
                    } else {
                        (w, h) = (a, b);
                    }
                }
            }
        } else if k.ends_with("density") {
            if let Ok(x) = v.parse() {
                if k.starts_with("override") {
                    od = x;
                } else {
                    d = x;
                }
            }
        }
    }
    (if ow > 0 { ow } else { w }, if oh > 0 { oh } else { h }, if od > 0 { od } else { d })
}

/// "483 920" / "483-920" → "483920"; None unless exactly six digits.
pub fn normalize_code(s: &str) -> Option<String> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    let others = s.chars().any(|c| !c.is_ascii_digit() && c != ' ' && c != '-');
    (digits.len() == 6 && !others).then_some(digits)
}

// ------------------------------------------------------------------------------------------------- Android keys

pub mod android {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const DPAD_UP: u32 = 19;
    pub const DPAD_DOWN: u32 = 20;
    pub const DPAD_LEFT: u32 = 21;
    pub const DPAD_RIGHT: u32 = 22;
    pub const VOL_UP: u32 = 24;
    pub const VOL_DOWN: u32 = 25;
    pub const SEARCH: u32 = 84;
    pub const MEDIA_PLAY_PAUSE: u32 = 85;
    pub const MEDIA_NEXT: u32 = 87;
    pub const MEDIA_PREV: u32 = 88;
    pub const MOVE_HOME: u32 = 122;
    pub const MOVE_END: u32 = 123;
    pub const SYSRQ: u32 = 120;
    pub const VOL_MUTE: u32 = 164;
    pub const APP_SWITCH: u32 = 187;
    pub const ASSIST: u32 = 219;
    pub const BRIGHTNESS_DOWN: u32 = 220;
    pub const BRIGHTNESS_UP: u32 = 221;
    pub const SLEEP: u32 = 223;
    pub const ALL_APPS: u32 = 284;
    pub const PASTE: u32 = 279;
    pub const META_SHIFT: u32 = 0x1 | 0x40;
    pub const META_ALT: u32 = 0x02 | 0x10;
    pub const META_CTRL: u32 = 0x1000 | 0x2000;
    pub const META_CAPS: u32 = 0x100000;

    /// A HID usage (§8.4) → Android key code.
    pub fn keycode(hid: u32) -> Option<u32> {
        Some(match hid {
            0x04..=0x1D => 29 + (hid - 0x04),
            0x1E..=0x26 => 8 + (hid - 0x1E),
            0x27 => 7,
            0x28 => 66,
            0x29 => 111,
            0x2A => 67,
            0x2B => 61,
            0x2C => 62,
            0x2D => 69,
            0x2E => 70,
            0x2F => 71,
            0x30 => 72,
            0x31 | 0x32 | 0x64 => 73,
            0x33 => 74,
            0x34 => 75,
            0x35 => 68,
            0x36 => 55,
            0x37 => 56,
            0x38 => 76,
            0x39 => 115,
            0x3A..=0x45 => 131 + (hid - 0x3A),
            0x46 => SYSRQ,
            0x47 => 116,
            0x48 => 121,
            0x49 => 124,
            0x4A => MOVE_HOME,
            0x4B => 92,
            0x4C => 112,
            0x4D => MOVE_END,
            0x4E => 93,
            0x4F => DPAD_RIGHT,
            0x50 => DPAD_LEFT,
            0x51 => DPAD_DOWN,
            0x52 => DPAD_UP,
            0x53 => 143,
            0x54 => 154,
            0x55 => 155,
            0x56 => 156,
            0x57 => 157,
            0x58 => 160,
            0x59..=0x61 => 145 + (hid - 0x59),
            0x62 => 144,
            0x63 => 158,
            0x65 => 82,
            0x67 => 161,
            0x7F => VOL_MUTE,
            0x80 => VOL_UP,
            0x81 => VOL_DOWN,
            0xE0 => 113,
            0xE1 => 59,
            0xE2 => 57,
            0xE3 => 117,
            0xE4 => 114,
            0xE5 => 60,
            0xE6 => 58,
            0xE7 => 118,
            _ => return None,
        })
    }

    pub fn is_modifier(hid: u32) -> bool {
        (0xE0..=0xE7).contains(&hid) || hid == 0x39
    }

    /// §8.3 mods → Android meta state (Ctrl and the Super key both mean Ctrl: Android's shortcut key).
    pub fn meta(mods: u32) -> u32 {
        let mut m = 0;
        if mods & 1 != 0 {
            m |= META_SHIFT;
        }
        if mods & (2 | 8) != 0 {
            m |= META_CTRL;
        }
        if mods & 4 != 0 {
            m |= META_ALT;
        }
        if mods & 16 != 0 {
            m |= META_CAPS;
        }
        m
    }
}

// ------------------------------------------------------------------------------------------------- the window's input

/// The mirror window's input (the same JSON as normal mirroring) → scrcpy controls. A click is a real finger (down,
/// moves, up with the user's timing); wheel and touchpad scrolls become scroll events at the pointer; printable keys go
/// as text, the rest as key codes with meta state; Ctrl/Super+C/X/V sync the clipboard; Esc is Back.
#[derive(Default)]
pub struct Input {
    pub frame: (u32, u32),
    /// The panel's long side and density (`wm size` / `wm density`), for scroll speed.
    pub physical_long: u32,
    pub density: u32,
    x: f64,
    y: f64,
    touching: bool,
    held: HashMap<u32, (u32, u32, u32)>,
    swallowed: HashSet<u32>,
    clip_seq: u64,
}

impl Input {
    /// Must match the window's division of precise scroll deltas.
    pub const WINDOW_GAIN: f64 = 1.6;

    pub fn set_frame(&mut self, w: u32, h: u32) -> Vec<Control> {
        let mut out = vec![];
        if self.touching {
            out.push(self.touch(MOTION_UP));
            self.touching = false;
        }
        self.frame = (w, h);
        out
    }

    fn has_frame(&self) -> bool {
        self.frame.0 > 0 && self.frame.1 > 0
    }

    fn px(&self) -> (i32, i32) {
        let (w, h) = (self.frame.0.max(1) as f64, self.frame.1.max(1) as f64);
        (((self.x * w).floor()).min(w - 1.0) as i32, ((self.y * h).floor()).min(h - 1.0) as i32)
    }

    fn touch(&self, action: u8) -> Control {
        let (x, y) = self.px();
        Control::Touch { action, x, y, w: self.frame.0.min(65535) as u16, h: self.frame.1.min(65535) as u16, pressure: if action == MOTION_UP { 0.0 } else { 1.0 } }
    }

    fn press(k: u32, meta: u32) -> Vec<Control> {
        vec![Control::Keycode { action: KEY_DOWN, keycode: k, repeat: 0, meta }, Control::Keycode { action: KEY_UP, keycode: k, repeat: 0, meta }]
    }

    fn paste(&mut self, text: Option<String>) -> Vec<Control> {
        match text.filter(|t| !t.is_empty()) {
            Some(text) => {
                self.clip_seq += 1;
                vec![Control::SetClipboard { seq: self.clip_seq, text, paste: true }]
            }
            None => Self::press(android::PASTE, 0),
        }
    }

    /// `paste` gives this computer's clipboard text (read only for Ctrl+V / `paste`).
    pub fn translate(&mut self, m: &Value, paste: impl FnOnce() -> Option<String>) -> Vec<Control> {
        let f = |k: &str| m.get(k).and_then(|v| v.as_f64());
        match m.t() {
            Some("ptr_abs") => {
                let (Some(nx), Some(ny)) = (f("x"), f("y")) else { return vec![] };
                (self.x, self.y) = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
                if self.touching && self.has_frame() { vec![self.touch(MOTION_MOVE)] } else { vec![] }
            }
            Some("ptr_btn") => {
                if f("b").unwrap_or(0.0) != 0.0 || !self.has_frame() {
                    return vec![];
                }
                let down = m.get("down").and_then(|v| v.as_bool()) == Some(true);
                if down == self.touching {
                    return vec![];
                }
                self.touching = down;
                vec![self.touch(if down { MOTION_DOWN } else { MOTION_UP })]
            }
            Some("ptr_scroll") => {
                if !self.has_frame() || self.touching {
                    return vec![];
                }
                let (dx, dy, precise) = (f("dx").unwrap_or(0.0), f("dy").unwrap_or(0.0), m.get("px").and_then(|v| v.as_bool()) == Some(true));
                let (hs, vs) = if precise {
                    let video_long = self.frame.0.max(self.frame.1).max(1) as f64;
                    let phys = if self.physical_long > 0 { self.physical_long as f64 } else { video_long };
                    let dens = if self.density > 0 { self.density as f64 } else { 440.0 };
                    let k = Self::WINDOW_GAIN * (phys / video_long) / (64.0 * dens / 160.0);
                    ((dx * k) as f32, (-dy * k) as f32)
                } else {
                    (dx as f32, -dy as f32)
                };
                if hs == 0.0 && vs == 0.0 {
                    return vec![];
                }
                let (x, y) = self.px();
                vec![Control::Scroll { x, y, w: self.frame.0.min(65535) as u16, h: self.frame.1.min(65535) as u16, hs: hs.clamp(-16.0, 16.0), vs: vs.clamp(-16.0, 16.0) }]
            }
            Some("key") => self.key(m, paste),
            Some("action") => self.action(m.s("name").unwrap_or(""), paste),
            _ => vec![],
        }
    }

    /// Focus lost or the window closed: lift the finger and every key.
    pub fn release_all(&mut self) -> Vec<Control> {
        let mut out = vec![];
        if self.touching && self.has_frame() {
            out.push(self.touch(MOTION_UP));
        }
        self.touching = false;
        let mut keys: Vec<_> = self.held.drain().collect();
        keys.sort();
        out.extend(keys.into_iter().map(|(_, (k, meta, _))| Control::Keycode { action: KEY_UP, keycode: k, repeat: 0, meta }));
        self.swallowed.clear();
        out
    }

    fn key(&mut self, m: &Value, paste: impl FnOnce() -> Option<String>) -> Vec<Control> {
        let Some(hid) = m.u("hid").map(|h| h as u32) else { return vec![] };
        let down = m.get("down").and_then(|v| v.as_bool()) == Some(true);
        let mods = m.u("mods").unwrap_or(0) as u32;
        let rep = m.get("rep").and_then(|v| v.as_bool()) == Some(true);
        if !down {
            if self.swallowed.remove(&hid) {
                return vec![];
            }
            return self.held.remove(&hid).map(|(k, meta, _)| vec![Control::Keycode { action: KEY_UP, keycode: k, repeat: 0, meta }]).unwrap_or_default();
        }
        if android::is_modifier(hid) {
            return vec![];
        }
        if let Some(text) = m.s("text").filter(|t| !t.is_empty() && mods & (2 | 8) == 0) {
            self.swallowed.insert(hid);
            return vec![Control::Text(text.to_string())];
        }
        let (cmd, alt, shift) = (mods & (2 | 8) != 0, mods & 4 != 0, mods & 1 != 0);
        if cmd && !rep {
            match hid {
                0x06 => {
                    self.swallowed.insert(hid);
                    return vec![Control::GetClipboard(1)];
                }
                0x1B => {
                    self.swallowed.insert(hid);
                    return vec![Control::GetClipboard(2)];
                }
                0x19 => {
                    self.swallowed.insert(hid);
                    return self.paste(paste());
                }
                _ => {}
            }
        }
        let mut meta = android::meta(mods);
        let keycode = if hid == 0x29 {
            meta = 0;
            android::BACK
        } else if alt && [0x4F, 0x50, 0x2A, 0x4C].contains(&hid) {
            // Alt+arrow by word, Alt+Backspace a word: Ctrl on Android.
            meta = (meta & !android::META_ALT) | android::META_CTRL;
            match android::keycode(hid) {
                Some(k) => k,
                None => return vec![],
            }
        } else {
            match android::keycode(hid) {
                Some(k) => k,
                None => return vec![],
            }
        };
        let _ = shift;
        if rep {
            if let Some(h) = self.held.get_mut(&hid) {
                h.2 += 1;
                return vec![Control::Keycode { action: KEY_DOWN, keycode: h.0, repeat: h.2, meta: h.1 }];
            }
        }
        let mut out = vec![];
        if let Some((k, m0, _)) = self.held.insert(hid, (keycode, meta, 0)) {
            out.push(Control::Keycode { action: KEY_UP, keycode: k, repeat: 0, meta: m0 });
        }
        out.push(Control::Keycode { action: KEY_DOWN, keycode, repeat: 0, meta });
        out
    }

    fn action(&mut self, name: &str, paste: impl FnOnce() -> Option<String>) -> Vec<Control> {
        use android::*;
        match name {
            "back" => vec![Control::BackOrScreenOn(KEY_DOWN), Control::BackOrScreenOn(KEY_UP)],
            "home" => Self::press(HOME, 0),
            "recents" | "mission_control" | "app_expose" | "last_app" => Self::press(APP_SWITCH, 0),
            "app_drawer" => Self::press(ALL_APPS, 0),
            "notifications" => vec![Control::ExpandNotifications],
            "quick_settings" => vec![Control::ExpandSettings],
            "vol_up" => Self::press(VOL_UP, 0),
            "vol_down" => Self::press(VOL_DOWN, 0),
            "vol_mute" => Self::press(VOL_MUTE, 0),
            "brightness_up" => Self::press(BRIGHTNESS_UP, 0),
            "brightness_down" => Self::press(BRIGHTNESS_DOWN, 0),
            "media_play_pause" => Self::press(MEDIA_PLAY_PAUSE, 0),
            "media_next" => Self::press(MEDIA_NEXT, 0),
            "media_prev" => Self::press(MEDIA_PREV, 0),
            "assistant" => Self::press(ASSIST, 0),
            "spotlight" => Self::press(SEARCH, 0),
            "lock" => Self::press(SLEEP, 0),
            "screenshot" => Self::press(SYSRQ, 0),
            "rotate" => vec![Control::Rotate],
            "copy" => vec![Control::GetClipboard(1)],
            "paste" => self.paste(paste()),
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn controls_serialize_like_scrcpy() {
        // From scrcpy's app/tests/test_control_msg_serialize.c.
        let k = Control::Keycode { action: KEY_UP, keycode: 66, repeat: 5, meta: 0x41 }.bytes();
        assert_eq!(k, vec![0x00, 0x01, 0x00, 0x00, 0x00, 0x42, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x41]);
        assert_eq!(Control::Text("hello, world!".into()).bytes()[..5], [0x01, 0x00, 0x00, 0x00, 0x0d]);
        let t = Control::Touch { action: MOTION_DOWN, x: 100, y: 200, w: 1080, h: 1920, pressure: 1.0 }.bytes();
        assert_eq!(t.len(), 32);
        assert_eq!(&t[..10], &[0x02, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe]);
        assert_eq!(&t[22..24], &[0xff, 0xff], "full pressure");
        assert_eq!(Control::Scroll { x: 0, y: 0, w: 1, h: 1, hs: 16.0, vs: -16.0 }.bytes()[13..17], [0x7f, 0xff, 0x80, 0x00]);
        assert_eq!(Control::SetClipboard { seq: 2, text: "hi".into(), paste: true }.bytes(), vec![9, 0, 0, 0, 0, 0, 0, 0, 2, 1, 0, 0, 0, 2, b'h', b'i']);
        assert_eq!(Control::ResetVideo.bytes(), vec![17]);
        // Text is cut at a character boundary.
        let long = "é".repeat(200);
        let b = Control::Text(long).bytes();
        assert_eq!(u32::from_be_bytes([b[1], b[2], b[3], b[4]]), 300);
    }

    #[test]
    fn video_packets_become_access_units() {
        let mut session = vec![0x80, 0, 0, 0];
        session.extend_from_slice(&1080u32.to_be_bytes());
        session.extend_from_slice(&2400u32.to_be_bytes());
        assert_eq!(parse_header(&session), Some(Header::Session { w: 1080, h: 2400 }));
        let mut cfg = ((1u64 << 62).to_be_bytes()).to_vec();
        cfg.extend_from_slice(&3u32.to_be_bytes());
        let mut key = (((1u64 << 61) | 1234).to_be_bytes()).to_vec();
        key.extend_from_slice(&2u32.to_be_bytes());
        let mut a = Assembler::default();
        assert_eq!(a.packet(&parse_header(&cfg).unwrap(), vec![1, 2, 3]), Unit::None);
        assert_eq!(a.packet(&parse_header(&key).unwrap(), vec![4, 5]), Unit::Frame { data: vec![1, 2, 3, 4, 5], pts: 1234, key: true });
        assert_eq!(stream_start(CODEC_H264), StreamStart::Codec(CODEC_H264));
        assert_eq!(stream_start(1), StreamStart::Error);
        assert!(server_command(0x1234, 1920, 8_000_000, 60).contains("scid=00001234 log_level=info tunnel_forward=true"));
        assert_eq!(socket_name(0xFFFF_FFFF), "scrcpy_7fffffff");
    }

    #[test]
    fn clipboard_messages_from_the_phone() {
        let mut p = DeviceMessages::default();
        let mut m = vec![0, 0, 0, 0, 5];
        m.extend_from_slice(b"hello");
        assert!(p.feed(&m[..3]).is_empty(), "not complete yet");
        assert_eq!(p.feed(&m[3..]), vec!["hello".to_string()]);
        assert!(p.feed(&[1, 0, 0, 0, 0, 0, 0, 0, 7]).is_empty(), "an ack");
        p.feed(&[9]);
        assert!(p.failed, "unknown type: stop reading");
    }

    #[test]
    fn adb_answers_and_services() {
        assert_eq!(parse_pair("Successfully paired to 192.168.1.5:37000 [guid=adb-R5CR10-abc]"), Ok(Some("adb-R5CR10-abc".into())));
        assert_eq!(parse_pair("Failed: Wrong password or connection was dropped."), Err(Fail::WrongCode));
        assert_eq!(parse_connect("connected to 192.168.1.5:41000"), Ok(()));
        assert_eq!(parse_connect("failed to connect to '192.168.1.5:41000': Connection refused"), Err(Fail::WirelessDebuggingOff));
        assert_eq!(parse_connect("failed to authenticate to 192.168.1.5:41000"), Err(Fail::NotPaired));
        assert_eq!(parse_state("device\n"), None);
        assert_eq!(parse_state("error: device unauthorized"), Some(Fail::Unauthorized));
        assert_eq!(server_failure("[server] ERROR: Could not open video stream"), Some(Fail::ServerFailed("Could not open video stream".into())));
        assert_eq!(server_failure("The server version (5.0) does not match the client (5.0.1)"), Some(Fail::ServerMismatch));
        let list = parse_mdns("List of discovered mdns services\nadb-R5CR10-qqLBvB\t_adb-tls-connect._tcp\t192.168.1.5:41000\nadb-R5CR10-xx\t_adb-tls-pairing._tcp\t192.168.1.5:37000\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].serial().as_deref(), Some("R5CR10"));
        assert!(list[1].pairing);
        let connect: Vec<Service> = list.iter().filter(|s| !s.pairing).cloned().collect();
        assert_eq!(match_service(&connect, Some("R5CR10"), None, false).map(|s| s.port), Some(41000));
        assert_eq!(match_service(&connect, None, Some("192.168.1.5"), false).map(|s| s.port), Some(41000));
        assert!(match_service(&connect, Some("OTHER"), Some("10.0.0.1"), false).is_none());
        assert_eq!(parse_wm("Physical size: 1080x2400\nOverride size: 720x1600\nPhysical density: 420"), (720, 1600, 420));
        assert_eq!(normalize_code("483 920"), Some("483920".into()));
        assert_eq!(normalize_code("48392"), None);
        assert_eq!(normalize_code("48392a"), None);
        assert!(Fail::WirelessDebuggingOff.can_fall_back() && !Fail::ServerMismatch.can_fall_back());
    }

    #[test]
    fn the_windows_input_becomes_touches_and_keys() {
        let mut i = Input::default();
        assert!(i.translate(&json!({"t":"ptr_btn","b":0,"down":true}), || None).is_empty(), "no frame yet");
        i.set_frame(1000, 2000);
        i.translate(&json!({"t":"ptr_abs","x":0.5,"y":0.25}), || None);
        let d = i.translate(&json!({"t":"ptr_btn","b":0,"down":true}), || None);
        assert_eq!(d, vec![Control::Touch { action: MOTION_DOWN, x: 500, y: 500, w: 1000, h: 2000, pressure: 1.0 }]);
        assert!(matches!(i.translate(&json!({"t":"ptr_abs","x":0.6,"y":0.25}), || None)[..], [Control::Touch { action: MOTION_MOVE, x: 600, .. }]));
        assert!(i.translate(&json!({"t":"ptr_scroll","dx":0,"dy":1}), || None).is_empty(), "no scrolling while a finger is down");
        assert!(matches!(i.translate(&json!({"t":"ptr_btn","b":0,"down":false}), || None)[..], [Control::Touch { action: MOTION_UP, .. }]));
        assert!(matches!(i.translate(&json!({"t":"ptr_scroll","dx":0,"dy":2,"px":false}), || None)[..], [Control::Scroll { vs, .. }] if vs == -2.0));
        assert_eq!(i.translate(&json!({"t":"key","hid":4,"down":true,"mods":0,"text":"a"}), || None), vec![Control::Text("a".into())]);
        assert!(i.translate(&json!({"t":"key","hid":4,"down":false,"mods":0}), || None).is_empty(), "its key-up sends nothing");
        assert_eq!(i.translate(&json!({"t":"key","hid":6,"down":true,"mods":2}), || None), vec![Control::GetClipboard(1)], "Ctrl+C copies");
        assert!(matches!(i.translate(&json!({"t":"key","hid":0x19,"down":true,"mods":8}), || Some("from here".into()))[..], [Control::SetClipboard { paste: true, .. }]), "Super+V pastes this computer's clipboard");
        assert!(matches!(i.translate(&json!({"t":"key","hid":0x29,"down":true,"mods":0}), || None)[..], [Control::Keycode { keycode: android::BACK, .. }]), "Esc is Back");
        assert_eq!(i.release_all().len(), 1, "the held Esc is released");
        assert_eq!(i.translate(&json!({"t":"action","name":"home"}), || None).len(), 2);
        assert_eq!(android::keycode(0x28), Some(66));
        assert_eq!(android::meta(1 | 2), android::META_SHIFT | android::META_CTRL);
    }
}
