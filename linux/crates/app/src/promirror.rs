//! Pro mirroring on Linux (protocol.md §8.9, the Mac's ProMirror): a phone set up once (paired with this computer's
//! adb key over Wireless debugging) is shown and driven through adb and the bundled scrcpy server instead of the phone
//! app's screen share: no consent prompt, no recording chip, input as the shell user. The viewer window and its input
//! stay the same; only the stream underneath changes, and it falls back to normal mirroring when adb can't reach the
//! phone. Also "Mirror without asking" (§8.10) over the same adb link, and the setup.
//!
//! adb is the distribution's (`adb` / `android-tools`), or Google's platform-tools downloaded on request (x86_64). Our
//! adb never fights another: its own server port, its own key (HOME), no USB, no mDNS auto-connect.

use crate::service::Notice;
use crate::words::said;
use features::scrcpy::{self as sc, Control, Fail, Input, Service, Unit};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

const SERVER_JAR: &[u8] = include_bytes!("../assets/promirror/scrcpy-server-v5.0.1");
const ADB_SERVER_PORT: &str = "27150";
const PLATFORM_TOOLS: &str = "https://dl.google.com/android/repository/platform-tools-latest-linux.zip";
pub const PKG: &str = "com.shazan.airbridge";

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).unwrap_or_else(std::env::temp_dir).join("airbridge/promirror")
}

/// adb: the distribution's, else the one downloaded into AirBridge's folder.
pub fn adb_path() -> Option<PathBuf> {
    let own = data_dir().join("platform-tools/adb");
    if own.is_file() {
        return Some(own);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("adb")).find(|c| c.is_file()))
}

/// Google's platform-tools can be fetched for this computer (x86_64 Linux, with curl and unzip at hand).
pub fn can_download() -> bool {
    let has = |b: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(b).is_file()));
    std::env::consts::ARCH == "x86_64" && has("curl") && has("unzip")
}

struct Out {
    status: i32,
    out: String,
    err: String,
    timed_out: bool,
}

impl Out {
    fn text(&self) -> String {
        if self.err.is_empty() { self.out.clone() } else { format!("{}\n{}", self.out, self.err) }
    }
}

fn adb_command(args: &[&str]) -> Option<tokio::process::Command> {
    let bin = adb_path()?;
    let home = data_dir().join("adb-home");
    let _ = std::fs::create_dir_all(home.join(".android"));
    let mut c = tokio::process::Command::new(bin);
    c.args(args)
        .env("HOME", &home)
        .env("ANDROID_ADB_SERVER_PORT", ADB_SERVER_PORT)
        .env("ANDROID_ADB_LOG_PATH", data_dir().join("adb-server.log"))
        .env("ADB_MDNS_AUTO_CONNECT", "0")
        .env("ADB_USB", "0")
        .env("ADB_EMU", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    Some(c)
}

async fn run(args: &[&str], secs: u64) -> Out {
    let Some(mut c) = adb_command(args) else { return Out { status: -1, out: String::new(), err: "adb missing".into(), timed_out: false } };
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    match tokio::time::timeout(Duration::from_secs(secs), c.output()).await {
        Ok(Ok(o)) => Out { status: o.status.code().unwrap_or(-1), out: String::from_utf8_lossy(&o.stdout).into_owned(), err: String::from_utf8_lossy(&o.stderr).into_owned(), timed_out: false },
        Ok(Err(e)) => Out { status: -1, out: String::new(), err: e.to_string(), timed_out: false },
        Err(_) => Out { status: -1, out: String::new(), err: "timed out".into(), timed_out: true },
    }
}

// --------------------------------------------------------------------------------------------------- records

/// A phone set up for Pro mirroring.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub name: String,
    /// adb serial (from the pairing guid / mDNS name): finds the phone again when its address changes.
    pub serial: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// Use Pro mirroring when it's reachable (off = always normal mirroring).
    pub enabled: bool,
}

fn records_path() -> PathBuf {
    net::store::default_dir().join("promirror.json")
}

pub fn records() -> HashMap<String, Record> {
    std::fs::read(records_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_records(m: &HashMap<String, Record>) {
    if let Ok(j) = serde_json::to_vec_pretty(m) {
        let _ = std::fs::write(records_path(), j);
    }
}

pub fn record(peer: &str) -> Option<Record> {
    records().remove(peer)
}

pub fn set_enabled(peer: &str, on: bool) {
    let mut m = records();
    if let Some(r) = m.get_mut(peer) {
        r.enabled = on;
        write_records(&m);
    }
}

pub fn forget(peer: &str) {
    let mut m = records();
    if m.remove(peer).is_some() {
        write_records(&m);
    }
}

/// Show Screen uses Pro mirroring for this phone.
pub fn wanted(peer: &str) -> bool {
    record(peer).is_some_and(|r| r.enabled) && adb_path().is_some()
}

async fn services() -> Vec<Service> {
    let _ = run(&["start-server"], 10).await;
    sc::parse_mdns(&run(&["mdns", "services"], 5).await.out)
}

/// The adb serial of the phone, connected now, or why it isn't reachable (the Mac's ADBLink).
async fn connect(peer: &str, ip: Option<IpAddr>) -> Result<String, Fail> {
    let Some(rec) = record(peer) else { return Err(Fail::NotSetUp) };
    if adb_path().is_none() {
        return Err(Fail::AdbMissing);
    }
    let ip = ip.map(|i| i.to_string());
    let list: Vec<Service> = services().await.into_iter().filter(|s| !s.pairing).collect();
    let svc = sc::match_service(&list, rec.serial.as_deref(), ip.as_deref(), false).cloned();
    let mut candidates: Vec<(String, u16)> = vec![];
    if let Some(s) = &svc {
        candidates.push((s.host.clone(), s.port));
    }
    if let (Some(h), Some(p)) = (rec.host.clone(), rec.port) {
        if !candidates.contains(&(h.clone(), p)) {
            candidates.push((h, p));
        }
    }
    if candidates.is_empty() {
        return Err(Fail::WirelessDebuggingOff);
    }
    let mut last = Fail::WirelessDebuggingOff;
    let mut serial = None;
    for (h, p) in candidates {
        let hp = sc::host_port(&h, p);
        let o = run(&["connect", &hp], 8).await;
        if o.timed_out {
            last = Fail::Timeout;
            continue;
        }
        match sc::parse_connect(&o.text()) {
            Ok(()) => {
                let mut m = records();
                if let Some(r) = m.get_mut(peer) {
                    r.host = Some(h.clone());
                    r.port = Some(p);
                    if r.serial.is_none() {
                        r.serial = svc.as_ref().and_then(|s| s.serial());
                    }
                    write_records(&m);
                }
                serial = Some(hp);
                break;
            }
            Err(e) => last = e,
        }
    }
    let Some(serial) = serial else {
        return Err(if svc.is_none() && matches!(last, Fail::WirelessDebuggingOff | Fail::Timeout | Fail::NotOnNetwork) { Fail::WirelessDebuggingOff } else { last });
    };
    // A TLS transport reads "offline" for a moment while it authenticates.
    let mut state = Some(Fail::Offline);
    for _ in 0..8 {
        state = sc::parse_state(&run(&["-s", &serial, "get-state"], 6).await.text());
        if state != Some(Fail::Offline) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    match state {
        None => Ok(serial),
        Some(e) => Err(e),
    }
}

// --------------------------------------------------------------------------------------------------- sessions

enum Ctl {
    Input(Value),
}

static ACTIVE: Mutex<Option<HashMap<String, mpsc::UnboundedSender<Ctl>>>> = Mutex::new(None);
/// Where each phone is connected from (its adb service is found by it).
static IPS: Mutex<Option<HashMap<String, IpAddr>>> = Mutex::new(None);
/// Peers with per-device clipboard sync disabled: gates scrcpy clipboard autosync & paste.
static CLIP_OFF: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn init_clipboard_off(ids: HashSet<String>) {
    *CLIP_OFF.lock().unwrap() = Some(ids);
}

pub fn set_clipboard_off(peer: &str, off: bool) {
    let mut g = CLIP_OFF.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if off {
        set.insert(peer.to_string());
    } else {
        set.remove(peer);
    }
}

pub fn is_clipboard_off(peer: &str) -> bool {
    CLIP_OFF.lock().unwrap().as_ref().is_some_and(|s| s.contains(peer))
}

pub fn remember_ip(peer: &str, ip: Option<IpAddr>) {
    if let Some(ip) = ip {
        IPS.lock().unwrap().get_or_insert_with(HashMap::new).insert(peer.into(), ip);
    }
}

pub fn ip_of(peer: &str) -> Option<IpAddr> {
    IPS.lock().unwrap().as_ref().and_then(|m| m.get(peer).copied())
}

fn active<R>(f: impl FnOnce(&mut HashMap<String, mpsc::UnboundedSender<Ctl>>) -> R) -> R {
    f(ACTIVE.lock().unwrap().get_or_insert_with(HashMap::new))
}

/// The viewer's message for `peer`: taken when a Pro mirroring session runs for it (input, acks, stop).
pub fn input(peer: &str, m: &Value) -> bool {
    active(|a| a.get(peer).map(|tx| tx.send(Ctl::Input(m.clone())).is_ok())).unwrap_or(false)
}

/// Starts Pro mirroring `peer` into its viewer; `fallback` asks for normal mirroring when adb can't reach the phone.
/// `quality`: the chosen resolution and the pictures a second to ask for (features::quality).
pub fn start(peer: &str, name: &str, ip: Option<IpAddr>, quality: (String, u32), fallback: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mine = tx.clone();
    active(|a| a.insert(peer.to_string(), tx));
    let (peer, name) = (peer.to_string(), name.to_string());
    let _ = std::thread::Builder::new().name("pro-mirror".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        let r = rt.block_on(session(&peer, ip, rx, quality));
        // Only this session's own entry: a restart may have put the next one there already.
        active(|a| {
            if a.get(&peer).is_some_and(|t| t.same_channel(&mine)) {
                a.remove(&peer);
            }
        });
        if let Err(e) = r {
            eprintln!("airbridge: pro mirroring {name}: {e:?}");
            if e != Fail::StreamEnded {
                if e.can_fall_back() {
                    fallback();
                } else {
                    crate::xfer::desktop_notice("Pro mirroring", &e.message(&name));
                    fallback();
                }
            } else {
                crate::viewer::message(&peer, &json!({"t":"mirror_stop","reason":"ended"}));
            }
        }
    });
}

/// Another resolution or frame rate: ends the running session and starts a new one once the old one has let go of the
/// phone (or after 3 s).
pub fn restart(peer: &str, name: &str, ip: Option<IpAddr>, quality: (String, u32), fallback: impl FnOnce() + Send + 'static) {
    let old = active(|a| a.get(peer).cloned());
    if let Some(tx) = &old {
        let _ = tx.send(Ctl::Input(json!({"t":"mirror_stop"})));
    }
    let (peer, name) = (peer.to_string(), name.to_string());
    let _ = std::thread::Builder::new().name("pro-mirror-restart".into()).spawn(move || {
        for _ in 0..60 {
            let gone = active(|a| match (a.get(&peer), &old) {
                (Some(t), Some(o)) => !t.same_channel(o),
                _ => true,
            });
            if gone {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        start(&peer, &name, ip, quality, fallback);
    });
}

async fn read_exact(s: &mut tokio::net::tcp::OwnedReadHalf, n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    s.read_exact(&mut b).await.ok()?;
    Some(b)
}

async fn session(peer: &str, ip: Option<IpAddr>, mut rx: mpsc::UnboundedReceiver<Ctl>, quality: (String, u32)) -> Result<(), Fail> {
    let serial = connect(peer, ip).await?;
    // The server jar, pushed when the phone's copy differs in size.
    let jar = data_dir().join("scrcpy-server-v5.0.1");
    if std::fs::metadata(&jar).map_or(true, |m| m.len() != SERVER_JAR.len() as u64) {
        let _ = std::fs::create_dir_all(data_dir());
        std::fs::write(&jar, SERVER_JAR).map_err(|e| Fail::Other(e.to_string()))?;
    }
    let remote = run(&["-s", &serial, "shell", &format!("stat -c %s {} 2>/dev/null", sc::DEVICE_PATH)], 6).await;
    if remote.out.trim().parse::<usize>().ok() != Some(SERVER_JAR.len()) {
        let push = run(&["-s", &serial, "push", &jar.to_string_lossy(), sc::DEVICE_PATH], 40).await;
        if push.status != 0 {
            return Err(Fail::ServerFailed(sc::first_line(&push.text())));
        }
    }
    let mut input = Input::default();
    let (pw, ph, dens) = sc::parse_wm(&run(&["-s", &serial, "shell", "wm size; wm density"], 5).await.out);
    input.physical_long = pw.max(ph);
    input.density = dens;
    // Tunnel and server.
    let scid: u32 = rand::random::<u32>() & 0x7FFF_FFFF;
    let fwd = run(&["-s", &serial, "forward", "tcp:0", &format!("localabstract:{}", sc::socket_name(scid))], 6).await;
    let Ok(port) = fwd.out.trim().parse::<u16>() else { return Err(Fail::ServerFailed(sc::first_line(&fwd.text()))) };
    let cleanup = |serial: String, port: u16| async move {
        let _ = run(&["-s", &serial, "forward", "--remove", &format!("tcp:{port}")], 5).await;
    };
    let server_err: Arc<Mutex<Option<Fail>>> = Arc::default();
    let clip_sync = !is_clipboard_off(peer);
    let Some(mut cmd) = adb_command(&["-s", &serial, "shell", &sc::server_command_with_clipboard(scid, features::quality::pro_max_size(features::quality::resolution(&quality.0)), 10_000_000, quality.1, clip_sync)]) else { return Err(Fail::AdbMissing) };
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let Ok(mut server) = cmd.spawn() else { return Err(Fail::AdbMissing) };
    for pipe in [server.stdout.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), server.stderr.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)].into_iter().flatten() {
        let err = server_err.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(pipe).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                eprintln!("airbridge: pro mirror server: {l}");
                if let Some(e) = sc::server_failure(&l) {
                    err.lock().unwrap().get_or_insert(e);
                }
            }
        });
    }
    // Sockets: video first (its dummy byte proves the server listens), then control.
    let deadline = Instant::now() + Duration::from_secs(8);
    let video = loop {
        let failed = server_err.lock().unwrap().clone();
        if let Some(e) = failed {
            cleanup(serial.clone(), port).await;
            return Err(e);
        }
        if Instant::now() > deadline {
            cleanup(serial.clone(), port).await;
            return Err(Fail::Timeout);
        }
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)).await {
            let mut b = [0u8; 1];
            if let Ok(Ok(1)) = tokio::time::timeout(Duration::from_secs(2), s.read(&mut b)).await {
                break s;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let Ok(control) = TcpStream::connect(("127.0.0.1", port)).await else {
        cleanup(serial.clone(), port).await;
        return Err(Fail::StreamEnded);
    };
    let _ = video.set_nodelay(true);
    let _ = control.set_nodelay(true);
    let (mut vr, _vw) = video.into_split();
    let (mut cr, mut cw) = control.into_split();
    let head = async {
        read_exact(&mut vr, sc::DEVICE_NAME_LEN).await?;
        let c = read_exact(&mut vr, 4).await?;
        Some(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
    }
    .await;
    match head.map(sc::stream_start) {
        Some(sc::StreamStart::Codec(sc::CODEC_H264)) => {}
        Some(sc::StreamStart::Codec(_)) => return Err(Fail::ServerFailed("unexpected codec".into())),
        Some(sc::StreamStart::Disabled) => return Err(Fail::ServerFailed("video unavailable".into())),
        _ => {
            let e = server_err.lock().unwrap().clone().unwrap_or(Fail::ServerFailed(String::new()));
            return Err(e);
        }
    }
    // The phone's clipboard (copy / cut on it) comes here, unless clipboard sync is off for this device.
    let peer_clip = peer.to_string();
    tokio::spawn(async move {
        let mut parser = sc::DeviceMessages::default();
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n) = cr.read(&mut buf).await {
            if n == 0 || parser.failed {
                break;
            }
            for text in parser.feed(&buf[..n]) {
                if !is_clipboard_off(&peer_clip) {
                    platform::clipboard::Clipboard::new().set_text(&text);
                }
            }
        }
    });
    let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<Vec<Control>>();
    tokio::spawn(async move {
        while let Some(list) = ctl_rx.recv().await {
            for c in list {
                if cw.write_all(&c.bytes()).await.is_err() {
                    return;
                }
            }
        }
    });
    let peer_s = peer.to_string();
    let video_task = {
        let ctl_tx = ctl_tx.clone();
        let (frame_tx, frame_rx) = std::sync::mpsc::channel::<(u32, u32)>();
        let peer = peer_s.clone();
        let t = tokio::spawn(async move {
            let mut asm = sc::Assembler::default();
            loop {
                let Some(h) = read_exact(&mut vr, sc::HEADER).await else { break };
                let Some(header) = sc::parse_header(&h) else { break };
                let payload = match header {
                    sc::Header::Media { size, .. } if size > 0 && size < sc::MAX_PACKET => match read_exact(&mut vr, size).await {
                        Some(p) => p,
                        None => break,
                    },
                    sc::Header::Media { .. } => break,
                    sc::Header::Session { .. } => vec![],
                };
                match asm.packet(&header, payload) {
                    Unit::Session { w, h } => {
                        let _ = frame_tx.send((w, h));
                        crate::viewer::message(&peer, &json!({"t":"mirror_info","codec":"h264","w":w,"h":h,"display":{"w":w,"h":h},"fps":60}));
                    }
                    Unit::Frame { data, pts, key } => {
                        if !crate::viewer::frame(&peer, features::mirror::frame(pts, key, &data)) {
                            break; // the window closed
                        }
                    }
                    Unit::None => {}
                }
            }
            drop(ctl_tx);
        });
        (t, frame_rx)
    };
    let (video_task, frame_rx) = video_task;
    let paste = || {
        if is_clipboard_off(peer) {
            None
        } else {
            platform::clipboard::Clipboard::new().text()
        }
    };
    let mut ended = false;
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    while !ended {
        tokio::select! {
            c = rx.recv() => match c {
                None => ended = true,
                Some(Ctl::Input(m)) => match m.get("t").and_then(|t| t.as_str()) {
                    Some("mirror_stop") => ended = true,
                    Some("mirror_key") => { let _ = ctl_tx.send(vec![Control::ResetVideo]); }
                    Some("mirror_start" | "mirror_ack") => {}
                    _ => {
                        let list = input.translate(&m, paste);
                        if !list.is_empty() {
                            let _ = ctl_tx.send(list);
                        }
                    }
                },
            },
            _ = tick.tick() => {
                while let Ok((w, h)) = frame_rx.try_recv() {
                    let list = input.set_frame(w, h);
                    if !list.is_empty() {
                        let _ = ctl_tx.send(list);
                    }
                }
                if video_task.is_finished() {
                    ended = true;
                }
            }
        }
    }
    let _ = ctl_tx.send(input.release_all());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = server.start_kill();
    video_task.abort();
    cleanup(serial, port).await;
    if rx.is_closed() {
        return Ok(());
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------------- setup

/// What the panel's Pro mirroring setup shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupView {
    pub peer: String,
    pub name: String,
    pub text: String,
    pub need_code: bool,
    pub busy: bool,
    pub error: String,
    pub adb_missing: bool,
    pub can_download: bool,
    pub done: bool,
}

#[derive(Debug)]
pub enum Setup {
    Begin { peer: String, name: String, ip: Option<IpAddr> },
    Code(String),
    Download,
    Cancel,
}

/// The setup, one phone at a time: adb at hand, Wireless debugging's pairing code, pair, connect, saved.
pub async fn run_setup(sessions: net::host::Sessions, notify: Arc<dyn Fn(Notice) + Send + Sync>, mut rx: mpsc::UnboundedReceiver<Setup>) {
    let mut view: Option<SetupView> = None;
    let mut ip: Option<String> = None;
    let mut pairing: Option<Service> = None;
    let mut every = tokio::time::interval(Duration::from_millis(1200));
    let show = |v: &Option<SetupView>| notify(Notice::ProSetup(v.clone()));
    loop {
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { return };
                match m {
                    Setup::Begin { peer, name, ip: a } => {
                        ip = a.map(|i| i.to_string());
                        pairing = None;
                        // Developer options at the Wireless debugging row on the phone, when its app can (§8.9).
                        sessions.send(&peer, json!({"t":"adb_wifi","op":"open"}));
                        view = Some(SetupView { peer, name, ..Default::default() });
                    }
                    Setup::Cancel => view = None,
                    Setup::Download => {
                        if let Some(v) = view.as_mut() {
                            v.busy = true;
                            v.text = tr!("Downloading Android platform-tools from Google…");
                        }
                        show(&view);
                        let dir = data_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let zip = dir.join("platform-tools.zip");
                        let ok = tokio::process::Command::new("curl").args(["-fsSL", "-o"]).arg(&zip).arg(PLATFORM_TOOLS).status().await.is_ok_and(|s| s.success())
                            && tokio::process::Command::new("unzip").args(["-oq"]).arg(&zip).arg("-d").arg(&dir).status().await.is_ok_and(|s| s.success());
                        let _ = std::fs::remove_file(&zip);
                        if let Some(v) = view.as_mut() {
                            v.busy = false;
                            if !ok {
                                v.error = tr!("The download didn't work. Install adb from your distribution instead (the adb or android-tools package).");
                            }
                        }
                    }
                    Setup::Code(raw) => {
                        let (Some(v), Some(svc)) = (view.as_mut(), pairing.clone()) else { continue };
                        let Some(code) = sc::normalize_code(&raw) else {
                            v.error = said(&Fail::WrongCode.message(&v.name));
                            show(&view);
                            continue;
                        };
                        v.busy = true;
                        v.need_code = false;
                        v.error.clear();
                        v.text = "Pairing…".into();
                        show(&view);
                        let out = run(&["pair", &sc::host_port(&svc.host, svc.port), &code], 20).await;
                        let Some(v) = view.as_mut() else { continue };
                        match sc::parse_pair(&out.text()) {
                            Err(e) => {
                                v.busy = false;
                                v.need_code = e == Fail::WrongCode;
                                v.error = said(&e.message(&v.name));
                                if e != Fail::WrongCode {
                                    pairing = None;
                                }
                            }
                            Ok(guid) => {
                                v.text = tr!("Paired. Connecting…");
                                show(&view);
                                let peer = view.as_ref().map(|v| v.peer.clone()).unwrap_or_default();
                                let name = view.as_ref().map(|v| v.name.clone()).unwrap_or_default();
                                let mut m = records();
                                m.insert(peer.clone(), Record { name: name.clone(), serial: guid.as_deref().and_then(sc::serial_of), host: Some(svc.host.clone()), port: None, enabled: true });
                                write_records(&m);
                                // The debugging port differs from the pairing port: find it, connect, check.
                                let mut result = Err(Fail::WirelessDebuggingOff);
                                for _ in 0..6 {
                                    result = connect(&peer, svc.host.parse().ok()).await;
                                    if result.is_ok() {
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_secs(1)).await;
                                }
                                let Some(v) = view.as_mut() else { continue };
                                v.busy = false;
                                match result {
                                    Ok(_) => {
                                        v.done = true;
                                        v.text = tr!("Pro mirroring is set up. Showing {0} now uses it whenever Wireless debugging is on.", name);
                                    }
                                    Err(e) => v.error = said(&e.message(&name)),
                                }
                            }
                        }
                    }
                }
                show(&view);
            }
            _ = every.tick() => {
                let Some(v) = view.as_mut() else { continue };
                if v.busy || v.done {
                    continue;
                }
                let missing = adb_path().is_none();
                let mut changed = false;
                if missing != v.adb_missing {
                    v.adb_missing = missing;
                    v.can_download = missing && can_download();
                    changed = true;
                }
                if missing {
                    let want = if v.can_download {
                        tr!("Pro mirroring uses adb (Android's debugging tool). Install it from your distribution (the adb or android-tools package), or let AirBridge download Google's platform-tools.")
                    } else {
                        tr!("Pro mirroring uses adb (Android's debugging tool). Install it from your distribution: the adb or android-tools package.")
                    };
                    if v.text != want {
                        v.text = want;
                        changed = true;
                    }
                }
                let need_code = v.need_code;
                if changed {
                    show(&view);
                }
                if missing || need_code {
                    continue;
                }
                let list: Vec<Service> = services().await.into_iter().filter(|s| s.pairing).collect();
                let Some(v) = view.as_mut() else { continue };
                match sc::match_service(&list, None, ip.as_deref(), true) {
                    Some(s) => {
                        pairing = Some(s.clone());
                        v.need_code = true;
                        v.text = tr!("Enter the 6-digit Wi-Fi pairing code {0} shows.", v.name);
                    }
                    None => {
                        v.text = tr!("On {0}: Settings › Developer options › Wireless debugging: turn it on, then tap \"Pair device with pairing code\". (No Developer options? Tap Build number in About phone 7 times.)", v.name);
                    }
                }
                show(&view);
            }
        }
    }
}

/// §8.10 "Mirror without asking": the phone asks; this computer grants the app-op over its Pro mirroring adb link.
pub async fn mirror_trust(peer: &str, ip: Option<IpAddr>, m: &Value) -> Value {
    let op = m.get("op").and_then(|v| v.as_str()).unwrap_or("grant");
    let pkg = m.get("pkg").and_then(|v| v.as_str()).unwrap_or(PKG);
    let answer = |ok: bool, why: Option<&str>, msg: &str| {
        let mut a = json!({"t":"mirror_trust_result","op":op,"ok":ok});
        if let Some(w) = why {
            a["why"] = json!(w);
            a["msg"] = json!(msg);
        }
        a
    };
    if !(pkg == PKG || pkg.starts_with(&format!("{PKG}."))) || !matches!(op, "grant" | "revoke") {
        return answer(false, Some("failed"), "Only AirBridge can be allowed.");
    }
    let serial = match connect(peer, ip).await {
        Ok(s) => s,
        Err(Fail::NotSetUp) | Err(Fail::AdbMissing) => return answer(false, Some("setup"), "Set up Pro mirroring for this phone on the computer first (its device menu)."),
        Err(_) => return answer(false, Some("unreachable"), "The computer couldn't reach the phone. Turn on Wireless debugging and try again."),
    };
    let mode = if op == "grant" { "allow" } else { "default" };
    let _ = run(&["-s", &serial, "shell", &format!("appops set {pkg} PROJECT_MEDIA {mode}")], 8).await;
    let got = run(&["-s", &serial, "shell", &format!("appops get {pkg} PROJECT_MEDIA")], 8).await.out;
    let ok = if op == "grant" { got.contains("allow") } else { !got.contains("allow") };
    if ok { answer(true, None, "") } else { answer(false, Some("failed"), "The phone didn't accept it.") }
}
