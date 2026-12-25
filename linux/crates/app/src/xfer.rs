//! Files between devices (protocol.md §6). Received files go to "AirBridge Transfers" in the Downloads folder, written
//! off the network loop; partial files are removed when a transfer stops. Sending streams each file in 512 KiB chunks,
//! never more than the receiver's window ahead. The panel lists every transfer with its progress.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

use features::xfer::{self, FileInfo, Incoming, Outgoing};
use net::host::Sessions;
use net::store::Store;
use protocol::message::Read as _;
use serde_json::Value;

use crate::service::Notice;

/// One transfer as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    /// Unique here: "in:<peer>:<id>" or "out:<peer>:<id>".
    pub key: String,
    pub incoming: bool,
    pub device: String,
    /// The first file's name, "+ N more" when there are several.
    pub title: String,
    pub done: u64,
    pub total: u64,
    pub state: State,
    /// Received: where the files are.
    pub folder: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Waiting,
    Moving,
    Done,
    Failed(String),
}

type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// The downloads folder for received files: the desktop's own Downloads (XDG user dirs), then ~/Downloads.
pub fn save_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let downloads = std::fs::read_to_string(home.join(".config/user-dirs.dirs"))
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"').replace("$HOME", &home.to_string_lossy()))
        })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join("Downloads"));
    downloads.join("AirBridge Transfers")
}

enum Write_ {
    Chunk { file: u32, offset: u64, data: Vec<u8> },
    Done,
    Cancel,
}

struct In {
    tx: mpsc::SyncSender<Write_>,
}

/// Messages for an outgoing transfer's thread.
enum OutMsg {
    Accepted(Value),
    Rejected(String),
    Ack(u64),
    Complete,
    Cancelled,
}

/// Transfers by (device, transfer id).
type ByTransfer<T> = Arc<Mutex<HashMap<(String, u32), T>>>;
/// Where received clipboard content goes once complete: (file, mime) each.
pub type ClipSink = Box<dyn Fn(Vec<(PathBuf, String)>) + Send>;

/// §5.1: received clipboard images and files are kept here (a private cache, cleared after a day), not in Downloads.
fn clip_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache"))).unwrap_or_else(std::env::temp_dir).join("airbridge/clipboard");
    if let Ok(list) = std::fs::read_dir(&base) {
        for e in list.flatten() {
            let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 86_400);
            if old {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    base.join(stamp.to_string())
}

#[derive(Clone)]
pub struct Hub {
    sessions: Sessions,
    store: Arc<Mutex<Store>>,
    notify: Notify,
    incoming: ByTransfer<In>,
    outgoing: ByTransfer<mpsc::Sender<OutMsg>>,
    next_id: Arc<Mutex<u32>>,
    on_clip: Arc<Mutex<Option<ClipSink>>>,
}

impl Hub {
    pub fn new(sessions: Sessions, store: Arc<Mutex<Store>>, notify: Notify) -> Hub {
        Hub { sessions, store, notify, incoming: Arc::default(), outgoing: Arc::default(), next_id: Arc::new(Mutex::new(1)), on_clip: Arc::default() }
    }

    /// Who puts received clipboard content on the clipboard.
    pub fn set_clip_sink(&self, f: ClipSink) {
        *self.on_clip.lock().unwrap() = Some(f);
    }

    pub fn is_xfer(t: &str) -> bool {
        t.starts_with("xfer_")
    }

    fn show(&self, t: Transfer) {
        // Clipboard content moves quietly: it's not a transfer the person started or wants listed.
        if t.key.starts_with("clip:") {
            return;
        }
        (self.notify)(Notice::Transfer(t));
    }

    /// A transfer message from `peer` (named `device`).
    pub fn message(&self, peer: &str, device: &str, m: &Value) {
        let Some(id) = m.u("id").map(|v| v as u32) else { return };
        match m.t() {
            Some("xfer_offer") => self.offer(peer, device, m),
            Some("xfer_done") => {
                if let Some(i) = self.incoming.lock().unwrap().get(&(peer.to_string(), id)) {
                    let _ = i.tx.send(Write_::Done);
                }
            }
            Some("xfer_cancel") => {
                // "out" from the sender = the transfer I'm receiving, and the other way round.
                if m.s("dir") == Some("out") {
                    if let Some(i) = self.incoming.lock().unwrap().remove(&(peer.to_string(), id)) {
                        let _ = i.tx.send(Write_::Cancel);
                    }
                } else if let Some(tx) = self.outgoing.lock().unwrap().get(&(peer.to_string(), id)) {
                    let _ = tx.send(OutMsg::Cancelled);
                }
            }
            Some(t @ ("xfer_accept" | "xfer_reject" | "xfer_ack" | "xfer_complete")) => {
                if let Some(tx) = self.outgoing.lock().unwrap().get(&(peer.to_string(), id)) {
                    let _ = tx.send(match t {
                        "xfer_accept" => OutMsg::Accepted(m.clone()),
                        "xfer_reject" => OutMsg::Rejected(m.s("reason").unwrap_or("user").into()),
                        "xfer_ack" => OutMsg::Ack(m.u("received").unwrap_or(0)),
                        _ => OutMsg::Complete,
                    });
                }
            }
            _ => {}
        }
    }

    /// A chunk from `peer`.
    pub fn chunk(&self, peer: &str, frame: &[u8]) {
        let Some(c) = xfer::parse_chunk(frame) else { return };
        if let Some(i) = self.incoming.lock().unwrap().get(&(peer.to_string(), c.id)) {
            let _ = i.tx.send(Write_::Chunk { file: c.file, offset: c.offset, data: c.payload.to_vec() });
        }
    }

    /// `peer`'s session ended: its transfers stop (partial files are removed).
    pub fn gone(&self, peer: &str) {
        self.incoming.lock().unwrap().retain(|(p, _), i| {
            if p == peer {
                let _ = i.tx.send(Write_::Cancel);
            }
            p != peer
        });
        for ((p, _), tx) in self.outgoing.lock().unwrap().iter() {
            if p == peer {
                let _ = tx.send(OutMsg::Cancelled);
            }
        }
    }

    // ---------------------------------------------------------------------------------------------- receiving

    fn offer(&self, peer: &str, device: &str, m: &Value) {
        let Some((id, files)) = xfer::parse_offer(m) else { return };
        let clip = m.get("clip").and_then(|v| v.as_bool()) == Some(true);
        if clip && self.store.lock().unwrap().is_clipboard_off(peer) {
            return;
        }
        let dir = if clip { clip_dir() } else { save_dir() };
        if std::fs::create_dir_all(&dir).is_err() {
            self.sessions.send(peer, xfer::reject(id, "disk"));
            return;
        }
        // Final names now (unique in the folder and among this transfer's own files); bytes go to ".part" files.
        let mut names: Vec<String> = Vec::new();
        for f in &files {
            let n = xfer::unique_name(&xfer::safe_name(&f.name), |c| dir.join(c).exists() || names.iter().any(|x| x == c));
            names.push(n);
        }
        let (tx, rx) = mpsc::sync_channel(64); // bounded: the network waits if the disk is slower
        self.incoming.lock().unwrap().insert((peer.to_string(), id), In { tx });
        let every = m.get("ack").and_then(|v| v.as_u64());
        let mut yes = xfer::accept(id);
        if let Some(a) = every {
            yes["ack"] = serde_json::json!(a.clamp(64 * 1024, xfer::ACK_EVERY));
        }
        self.sessions.send(peer, yes);
        let key = format!("{}in:{peer}:{id}", if clip { "clip:" } else { "" });
        let title = title(&names);
        let mut t = Transfer { key, incoming: true, device: device.into(), title, done: 0, total: files.iter().map(|f| f.size).sum(), state: State::Moving, folder: Some(dir.clone()) };
        self.show(t.clone());
        let (hub, peer) = (self.clone(), peer.to_string());
        let _ = std::thread::Builder::new().name("xfer-in".into()).spawn(move || {
            let result = receive(&hub, &peer, id, &dir, &files, &names, every, rx, &mut t);
            hub.incoming.lock().unwrap().remove(&(peer.clone(), id));
            match result {
                Ok(true) => {
                    hub.sessions.send(&peer, xfer::complete(id, &names));
                    t.state = State::Done;
                    t.done = t.total;
                    if clip {
                        let items = names.iter().zip(&files).map(|(n, f)| (dir.join(n), f.mime.clone())).collect();
                        if let Some(sink) = hub.on_clip.lock().unwrap().as_ref() {
                            sink(items);
                        }
                    } else {
                        desktop_notice(&tr!("From {0}", t.device), &t.title);
                    }
                }
                Ok(false) => t.state = State::Failed(tr!("Cancelled").into()),
                Err(e) => {
                    hub.sessions.send(&peer, xfer::cancel(id, "in", "error"));
                    t.state = State::Failed(e);
                }
            }
            hub.show(t);
        });
    }

    // ---------------------------------------------------------------------------------------------- sending

    /// Sends `paths` to `peer` (named `device`).
    pub fn send(&self, peer: &str, device: &str, paths: Vec<PathBuf>) {
        self.send_as(peer, device, paths, false)
    }

    /// Sends what's on the clipboard (an image as one file, or copied files) to `peer`, which puts it on its own
    /// clipboard (§5.1; only to peers with `clip_media`).
    pub fn send_clip(&self, peer: &str, device: &str, paths: Vec<PathBuf>) {
        self.send_as(peer, device, paths, true)
    }

    fn send_as(&self, peer: &str, device: &str, paths: Vec<PathBuf>, clip: bool) {
        let files: Vec<(PathBuf, FileInfo)> = paths
            .into_iter()
            .filter_map(|p| {
                let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
                Some((p.clone(), (p.file_name()?.to_string_lossy().into_owned(), meta.len())))
            })
            .enumerate()
            .map(|(i, (p, (name, size)))| {
                let mime = mime_of(&name).into();
                (p, FileInfo { i: i as u32, name, size, mime })
            })
            .collect();
        if files.is_empty() {
            return;
        }
        let id = {
            let mut n = self.next_id.lock().unwrap();
            *n += 1;
            *n
        };
        let (tx, rx) = mpsc::channel();
        self.outgoing.lock().unwrap().insert((peer.to_string(), id), tx);
        let names: Vec<String> = files.iter().map(|(_, f)| f.name.clone()).collect();
        let total = files.iter().map(|(_, f)| f.size).sum();
        let mut t = Transfer { key: format!("{}out:{peer}:{id}", if clip { "clip:" } else { "" }), incoming: false, device: device.into(), title: title(&names), done: 0, total, state: State::Waiting, folder: None };
        self.show(t.clone());
        let (hub, peer) = (self.clone(), peer.to_string());
        let _ = std::thread::Builder::new().name("xfer-out".into()).spawn(move || {
            let result = send_files(&hub, &peer, id, &files, rx, &mut t);
            hub.outgoing.lock().unwrap().remove(&(peer.clone(), id));
            t.state = match result {
                Ok(()) => {
                    t.done = t.total;
                    State::Done
                }
                Err(e) => State::Failed(e),
            };
            hub.show(t);
        });
    }
}

fn title(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n => format!("{} + {} more", names[0], n - 1),
    }
}

/// Writes one transfer. Ok(true): every file saved; Ok(false): cancelled; Err: could not write.
#[allow(clippy::too_many_arguments)]
fn receive(hub: &Hub, peer: &str, id: u32, dir: &Path, files: &[FileInfo], names: &[String], every: Option<u64>, rx: mpsc::Receiver<Write_>, t: &mut Transfer) -> Result<bool, String> {
    let parts: Vec<PathBuf> = names.iter().map(|n| dir.join(format!("{n}.airbridge-part"))).collect();
    let cleanup = || {
        for p in &parts {
            let _ = std::fs::remove_file(p);
        }
    };
    let mut open: HashMap<u32, File> = HashMap::new();
    let mut state = Incoming::new(files.to_vec()).asked(every);
    // Zero-size files have no chunks.
    for (i, f) in files.iter().enumerate() {
        if f.size == 0 {
            File::create(&parts[i]).map_err(|e| e.to_string())?;
        }
    }
    let mut last_shown = std::time::Instant::now();
    loop {
        match rx.recv() {
            Ok(Write_::Chunk { file, offset, data }) => {
                let Some(part) = parts.get(file as usize) else { continue };
                let f = match open.get_mut(&file) {
                    Some(f) => f,
                    None => {
                        let f = File::create(part).map_err(|e| e.to_string())?;
                        open.entry(file).or_insert(f)
                    }
                };
                use std::io::Seek;
                if f.seek(std::io::SeekFrom::Start(offset)).and_then(|_| f.write_all(&data)).is_err() {
                    cleanup();
                    return Err(tr!("Couldn't save (disk full?)").into());
                }
                if let Some(received) = state.on_chunk(file, data.len() as u64) {
                    hub.sessions.send(peer, xfer::ack(id, received));
                }
                if state.per_file.get(file as usize).zip(files.get(file as usize)).is_some_and(|(got, info)| *got >= info.size) {
                    open.remove(&file); // closed
                }
                t.done = state.received;
                if last_shown.elapsed() > std::time::Duration::from_millis(150) {
                    last_shown = std::time::Instant::now();
                    hub.show(t.clone());
                }
            }
            Ok(Write_::Done) => {
                if !state.complete() {
                    cleanup();
                    return Err(tr!("Some files didn't arrive").into());
                }
                drop(open);
                for (i, part) in parts.iter().enumerate() {
                    std::fs::rename(part, dir.join(&names[i])).map_err(|e| e.to_string())?;
                }
                return Ok(true);
            }
            Ok(Write_::Cancel) | Err(_) => {
                cleanup();
                return Ok(false);
            }
        }
    }
}

fn send_files(hub: &Hub, peer: &str, id: u32, files: &[(PathBuf, FileInfo)], rx: mpsc::Receiver<OutMsg>, t: &mut Transfer) -> Result<(), String> {
    let infos: Vec<FileInfo> = files.iter().map(|(_, f)| f.clone()).collect();
    let mut offer = xfer::offer(id, &infos);
    offer["ack"] = serde_json::json!(xfer::Pacer::ACK_EVERY);
    if t.key.starts_with("clip:") {
        offer["clip"] = serde_json::json!(true);
    }
    hub.sessions.send(peer, offer);
    let mut flow = Outgoing::new(t.total);
    let mut pace = xfer::Pacer::default();
    let began = std::time::Instant::now();
    let now = || began.elapsed().as_secs_f64();
    // Wait for the answer (a person may be asked on the other side).
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(120)) {
            Ok(OutMsg::Accepted(m)) => {
                flow.accepted(&m);
                pace.fine = m.get("ack").and_then(|v| v.as_u64()).is_some_and(|a| a <= xfer::Pacer::ACK_EVERY);
                break;
            }
            Ok(OutMsg::Rejected(r)) => return Err(if r == "disk" { tr!("No room on the other device") } else { tr!("Declined") }),
            Ok(OutMsg::Cancelled) | Err(_) => return Err(tr!("Cancelled").into()),
            Ok(_) => {}
        }
    }
    t.state = State::Moving;
    hub.show(t.clone());
    let mut buf = vec![0u8; xfer::CHUNK];
    let mut last_shown = std::time::Instant::now();
    for (path, info) in files {
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        let mut offset = 0u64;
        while offset < info.size {
            let piece = if crate::control::busy() { xfer::Pacer::SMALL_CHUNK } else { xfer::CHUNK };
            let n = f.read(&mut buf[..piece]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            // Within the window: wait for acks first.
            while !flow.may_send(n as u64) || (flow.sent > flow.acked && flow.sent + n as u64 - flow.acked > pace.limit(crate::control::busy())) {
                match rx.recv_timeout(std::time::Duration::from_secs(30)) {
                    Ok(OutMsg::Ack(r)) => {
                        flow.on_ack(r);
                        pace.acked(r, now());
                    }
                    Ok(OutMsg::Cancelled) | Err(_) => {
                        hub.sessions.send(peer, xfer::cancel(id, "out", "error"));
                        return Err(tr!("The connection stopped").into());
                    }
                    Ok(_) => {}
                }
            }
            if !hub.sessions.send_binary(peer, xfer::chunk(id, info.i, offset, &buf[..n])) {
                return Err(tr!("The connection stopped").into());
            }
            offset += n as u64;
            flow.sent += n as u64;
            pace.sent(flow.sent, now());
            while let Ok(m) = rx.try_recv() {
                match m {
                    OutMsg::Ack(r) => {
                        flow.on_ack(r);
                        pace.acked(r, now());
                    }
                    OutMsg::Cancelled => return Err(tr!("Cancelled on the other device").into()),
                    _ => {}
                }
            }
            t.done = flow.sent;
            if last_shown.elapsed() > std::time::Duration::from_millis(150) {
                last_shown = std::time::Instant::now();
                hub.show(t.clone());
            }
        }
    }
    hub.sessions.send(peer, xfer::done(id));
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(OutMsg::Complete) => return Ok(()),
            Ok(OutMsg::Ack(r)) => flow.on_ack(r),
            Ok(OutMsg::Cancelled) | Err(_) => return Err(tr!("The other device didn't confirm").into()),
            Ok(_) => {}
        }
    }
}

fn mime_of(name: &str) -> &'static str {
    match name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("zip") => "application/zip",
        Some("apk") => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

/// A desktop notification (any freedesktop desktop), when `notify-send` is there.
pub fn desktop_notice(title: &str, body: &str) {
    // Straight to the desktop's notification service (notify-send isn't installed everywhere).
    let (title, body) = (crate::words::said(title), crate::words::said(body));
    let _ = std::thread::Builder::new().name("notice".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        rt.block_on(async {
            if let Some(n) = platform::notify::Notifier::new().await {
                let b = platform::notify::Banner { replaces: 0, app: "AirBridge", icon: "airbridge", title: &title, body: &body, actions: &[], reply: None, call: false, quiet: false };
                n.show(&b).await;
            }
        });
    });
}
