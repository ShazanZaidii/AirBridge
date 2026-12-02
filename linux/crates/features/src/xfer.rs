//! File transfer (protocol.md §6): offers, chunk frames, the receiver's window and acks, the sender's flow control, and
//! safe file names. Pure; the app reads and writes the files.

use protocol::message::{msg, Read};
use serde_json::{json, Value};

pub const KIND_CHUNK: u8 = 0x01;
/// 512 KiB chunks; the receiver's window (8 MiB, a nearly full disk may offer more); an ack at least every 1 MiB.
pub const CHUNK: usize = 512 * 1024;
pub const WINDOW: u64 = 8 * 1024 * 1024;
pub const ACK_EVERY: u64 = 1024 * 1024;
pub const MAX_WINDOW: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct FileInfo {
    pub i: u32,
    pub name: String,
    pub size: u64,
    pub mime: String,
}

pub fn offer(id: u32, files: &[FileInfo]) -> Value {
    let list: Vec<Value> = files.iter().map(|f| json!({"i": f.i, "name": f.name, "size": f.size, "mime": f.mime})).collect();
    let total: u64 = files.iter().map(|f| f.size).sum();
    msg("xfer_offer").num("id", id).value("files", Value::Array(list)).num("total", total).build()
}

pub fn parse_offer(m: &Value) -> Option<(u32, Vec<FileInfo>)> {
    let id = m.u("id")? as u32;
    let files = m.get("files")?.as_array()?;
    let mut out = Vec::new();
    for f in files {
        out.push(FileInfo { i: f.u("i")? as u32, name: f.s("name").unwrap_or("file").into(), size: f.u("size")?, mime: f.s("mime").unwrap_or("").into() });
    }
    Some((id, out))
}

/// The window this computer offers when receiving: 32 MiB, like Android, so a moment of slow disk or Wi-Fi never
/// stops the sender (§6.4 allows up to 64 MiB).
pub const RECEIVE_WINDOW: u64 = 32 * 1024 * 1024;

pub fn accept(id: u32) -> Value {
    msg("xfer_accept").num("id", id).num("window", RECEIVE_WINDOW).build()
}
pub fn reject(id: u32, reason: &str) -> Value {
    msg("xfer_reject").num("id", id).str("reason", reason).build()
}
pub fn ack(id: u32, received: u64) -> Value {
    msg("xfer_ack").num("id", id).num("received", received).build()
}
pub fn done(id: u32) -> Value {
    msg("xfer_done").num("id", id).build()
}
pub fn complete(id: u32, saved: &[String]) -> Value {
    msg("xfer_complete").num("id", id).value("ok", json!(true)).value("saved", json!(saved)).build()
}
/// `dir` from the sender of the cancel: "out" = my outgoing transfer, "in" = the one I'm receiving.
pub fn cancel(id: u32, dir: &str, reason: &str) -> Value {
    msg("xfer_cancel").num("id", id).str("dir", dir).str("reason", reason).build()
}

/// A chunk frame: kind, transfer id, file index, offset, payload.
pub fn chunk(id: u32, file: u32, offset: u64, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(17 + payload.len());
    f.push(KIND_CHUNK);
    f.extend_from_slice(&id.to_be_bytes());
    f.extend_from_slice(&file.to_be_bytes());
    f.extend_from_slice(&offset.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

#[derive(Debug, PartialEq)]
pub struct Chunk<'a> {
    pub id: u32,
    pub file: u32,
    pub offset: u64,
    pub payload: &'a [u8],
}

pub fn parse_chunk(f: &[u8]) -> Option<Chunk<'_>> {
    if f.len() < 17 || f[0] != KIND_CHUNK {
        return None;
    }
    Some(Chunk {
        id: u32::from_be_bytes(f[1..5].try_into().ok()?),
        file: u32::from_be_bytes(f[5..9].try_into().ok()?),
        offset: u64::from_be_bytes(f[9..17].try_into().ok()?),
        payload: &f[17..],
    })
}

/// §6.3: a received name made safe to save: the last path component, no control or reserved characters, no leading
/// or trailing dots and spaces, Windows reserved names prefixed, at most 200 bytes, "file" when nothing is left.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = last.chars().filter(|c| !c.is_control() && !"<>:\"|?*/\\".contains(*c)).collect();
    s = s.trim_matches(|c| c == '.' || c == ' ').to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0');
    if reserved {
        s.insert(0, '_');
    }
    while s.len() > 200 {
        s.pop();
    }
    if s.is_empty() {
        "file".into()
    } else {
        s
    }
}

/// `name`, or `name (2)`, `name (3)`… before the extension, whichever `exists` says is free.
pub fn unique_name(name: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(name) {
        return name.into();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..).map(|n| format!("{stem} ({n}){ext}")).find(|c| !exists(c)).unwrap()
}

/// The sender's side of one transfer: how much may be in flight.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub window: u64,
    pub sent: u64,
    pub acked: u64,
    pub total: u64,
}

impl Outgoing {
    pub fn new(total: u64) -> Outgoing {
        Outgoing { window: WINDOW, sent: 0, acked: 0, total }
    }
    pub fn accepted(&mut self, m: &Value) {
        self.window = m.u("window").unwrap_or(WINDOW).clamp(CHUNK as u64, MAX_WINDOW);
    }
    /// A chunk of `len` bytes may go now (§6.1: never more than `window` unacknowledged).
    pub fn may_send(&self, len: u64) -> bool {
        self.sent + len - self.acked <= self.window || self.sent == self.acked
    }
    pub fn on_ack(&mut self, received: u64) {
        self.acked = self.acked.max(received.min(self.sent));
    }
}

/// The receiver's side of one transfer: progress and when to ack.
#[derive(Debug, Clone)]
pub struct Incoming {
    pub files: Vec<FileInfo>,
    pub received: u64,
    pub acked: u64,
    pub per_file: Vec<u64>,
}

impl Incoming {
    pub fn new(files: Vec<FileInfo>) -> Incoming {
        let n = files.len();
        Incoming { files, received: 0, acked: 0, per_file: vec![0; n] }
    }
    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
    /// A chunk arrived; Some(received) when an ack is due (every 1 MiB and at the end of each file).
    pub fn on_chunk(&mut self, file: u32, len: u64) -> Option<u64> {
        let f = file as usize;
        if f >= self.files.len() {
            return None;
        }
        self.per_file[f] += len;
        self.received += len;
        let file_done = self.per_file[f] >= self.files[f].size;
        if self.received - self.acked >= ACK_EVERY || file_done {
            self.acked = self.received;
            return Some(self.received);
        }
        None
    }
    /// Every file has all its bytes.
    pub fn complete(&self) -> bool {
        self.files.iter().zip(&self.per_file).all(|(f, got)| *got >= f.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\me\\report.pdf"), "report.pdf");
        assert_eq!(safe_name("  .hidden.  "), "hidden");
        assert_eq!(safe_name("a<b>c:d\"e|f?g*h"), "abcdefgh");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("COM3"), "_COM3");
        assert_eq!(safe_name("COM0.txt"), "COM0.txt");
        assert_eq!(safe_name("\u{0}\u{7}"), "file");
        assert!(safe_name(&"x".repeat(300)).len() <= 200);
    }

    #[test]
    fn duplicates_get_a_number() {
        let taken = ["photo.jpg", "photo (2).jpg"];
        assert_eq!(unique_name("photo.jpg", |n| taken.contains(&n)), "photo (3).jpg");
        assert_eq!(unique_name("notes", |n| n == "notes"), "notes (2)");
        assert_eq!(unique_name("new.txt", |_| false), "new.txt");
    }

    #[test]
    fn chunks_round_trip() {
        let f = chunk(7, 1, 1024, b"hello");
        assert_eq!(parse_chunk(&f), Some(Chunk { id: 7, file: 1, offset: 1024, payload: b"hello" }));
        assert_eq!(parse_chunk(&[0x03, 0, 0]), None);
    }

    #[test]
    fn offers_round_trip() {
        let files = vec![FileInfo { i: 0, name: "a.txt".into(), size: 3, mime: "text/plain".into() }];
        let m = offer(4, &files);
        assert_eq!(m.u("total"), Some(3));
        assert_eq!(parse_offer(&m), Some((4, files)));
    }

    #[test]
    fn the_sender_keeps_within_the_window() {
        let mut o = Outgoing::new(100 * 1024 * 1024);
        o.accepted(&json!({"t":"xfer_accept","id":1,"window": 1048576}));
        o.sent = 1024 * 1024;
        assert!(!o.may_send(CHUNK as u64), "a full window waits");
        o.on_ack(512 * 1024);
        assert!(o.may_send(CHUNK as u64));
        o.on_ack(u64::MAX);
        assert_eq!(o.acked, o.sent, "an ack never counts more than was sent");
    }

    #[test]
    fn the_receiver_acks_every_mebibyte_and_each_file_end() {
        let mut r = Incoming::new(vec![
            FileInfo { i: 0, name: "big".into(), size: 3 * 1024 * 1024, mime: String::new() },
            FileInfo { i: 1, name: "small".into(), size: 10, mime: String::new() },
        ]);
        assert_eq!(r.on_chunk(0, 512 * 1024), None);
        assert_eq!(r.on_chunk(0, 512 * 1024), Some(1024 * 1024));
        r.on_chunk(0, 1024 * 1024);
        assert_eq!(r.on_chunk(0, 1024 * 1024), Some(3 * 1024 * 1024), "end of the first file");
        assert!(!r.complete());
        assert_eq!(r.on_chunk(1, 10), Some(3 * 1024 * 1024 + 10));
        assert!(r.complete());
        assert_eq!(r.on_chunk(9, 1), None, "unknown file index");
    }
}
