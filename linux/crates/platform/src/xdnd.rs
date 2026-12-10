//! The drop strip for carrying dragged files across an edge (§8.8) on X11: a thin window on the edge that speaks XDND
//! (the drag-and-drop protocol every X11 file manager uses). While a drag of files is over it, it learns the files; when
//! they are dropped on it (the pointer is held there while carrying), it takes them as a copy that does nothing here, so
//! nothing is dropped on this computer and the files go to the other device instead.

use crate::edges::Side;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// One dragged file, read from the drag's `text/uri-list`.
#[derive(Debug, Clone, PartialEq)]
pub struct DragFile {
    pub path: String,
    pub name: String,
    /// image, video, audio, folder or file.
    pub kind: String,
    pub size: u64,
}

/// `text/uri-list` → local paths (`file://` only; comments and other schemes skipped).
pub fn paths_of(uri_list: &str) -> Vec<String> {
    uri_list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("file://"))
        .map(|rest| rest.find('/').map_or(rest, |i| &rest[i..])) // drop a host part ("file://localhost/…")
        .filter_map(percent_decode)
        .collect()
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What kind of item a path is, for the ghost on the other side.
pub fn kind_of(path: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "svg" | "tif" | "tiff" => "image",
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => "video",
        "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" => "audio",
        _ => "file",
    }
}

fn describe(paths: &[String]) -> Vec<DragFile> {
    paths
        .iter()
        .map(|p| {
            let meta = std::fs::metadata(p).ok();
            let dir = meta.as_ref().is_some_and(|m| m.is_dir());
            DragFile {
                path: p.clone(),
                name: p.trim_end_matches('/').rsplit('/').next().unwrap_or(p).to_string(),
                kind: kind_of(p, dir).into(),
                size: meta.filter(|m| m.is_file()).map_or(0, |m| m.len()),
            }
        })
        .collect()
}

struct Atoms {
    aware: u32,
    enter: u32,
    position: u32,
    status: u32,
    leave: u32,
    drop: u32,
    finished: u32,
    selection: u32,
    type_list: u32,
    copy: u32,
    uri_list: u32,
    prop: u32,
}

/// What happened on the strip.
pub enum DndEvent {
    /// A drag with files is over the strip (or left it: empty).
    Files(Vec<DragFile>),
    /// They were dropped on it.
    Dropped(Vec<String>),
}

pub struct Strip {
    win: u32,
    atoms: Atoms,
    source: Option<u32>,
    files: Vec<String>,
    /// Accept a drop (only while carrying: a drop on the strip otherwise is refused, so nothing is lost).
    pub accept: bool,
}

impl Strip {
    pub fn new(conn: &RustConnection, root: u32) -> Option<Strip> {
        let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        let atoms = Atoms {
            aware: atom("XdndAware")?,
            enter: atom("XdndEnter")?,
            position: atom("XdndPosition")?,
            status: atom("XdndStatus")?,
            leave: atom("XdndLeave")?,
            drop: atom("XdndDrop")?,
            finished: atom("XdndFinished")?,
            selection: atom("XdndSelection")?,
            type_list: atom("XdndTypeList")?,
            copy: atom("XdndActionCopy")?,
            uri_list: atom("text/uri-list")?,
            prop: atom("AIRBRIDGE_DND")?,
        };
        let win = conn.generate_id().ok()?;
        let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0).event_mask(EventMask::PROPERTY_CHANGE);
        conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT, &aux).ok()?;
        conn.change_property32(PropMode::REPLACE, win, atoms.aware, AtomEnum::ATOM, &[5]).ok()?;
        conn.flush().ok()?;
        Some(Strip { win, atoms, source: None, files: vec![], accept: false })
    }

    /// On `side` over `from..to` pixels of a `screen`-sized desktop.
    pub fn show(&self, conn: &RustConnection, side: Side, from: f64, to: f64, screen: (f64, f64)) {
        let thick = 3.0;
        let (x, y, w, h) = match side {
            Side::Left => (0.0, from, thick, to - from),
            Side::Right => (screen.0 - thick, from, thick, to - from),
            Side::Top => (from, 0.0, to - from, thick),
            Side::Bottom => (from, screen.1 - thick, to - from, thick),
        };
        let _ = conn.configure_window(self.win, &ConfigureWindowAux::new().x(x as i32).y(y as i32).width(w.max(1.0) as u32).height(h.max(1.0) as u32).stack_mode(StackMode::ABOVE));
        let _ = conn.map_window(self.win);
        let _ = conn.flush();
    }

    pub fn hide(&mut self, conn: &RustConnection) {
        let _ = conn.unmap_window(self.win);
        let _ = conn.flush();
        self.accept = false;
    }

    fn send(&self, conn: &RustConnection, to: u32, kind: u32, data: [u32; 5]) {
        let ev = ClientMessageEvent::new(32, to, kind, data);
        let _ = conn.send_event(false, to, EventMask::NO_EVENT, ev);
        let _ = conn.flush();
    }

    /// An XDND client message for the strip; Some when something worth telling happened.
    pub fn client_message(&mut self, conn: &RustConnection, e: &ClientMessageEvent) -> Option<DndEvent> {
        if e.window != self.win {
            return None;
        }
        let d = e.data.as_data32();
        let a = &self.atoms;
        if e.type_ == a.enter {
            self.source = Some(d[0]);
            self.files.clear();
            let types: Vec<u32> = if d[1] & 1 == 1 {
                conn.get_property(false, d[0], a.type_list, AtomEnum::ATOM, 0, 64).ok()?.reply().ok()?.value32().map(|v| v.collect()).unwrap_or_default()
            } else {
                d[2..5].to_vec()
            };
            if types.contains(&a.uri_list) {
                // Ask the dragging app for the list (it answers with a SelectionNotify).
                let _ = conn.convert_selection(self.win, a.selection, a.uri_list, a.prop, x11rb::CURRENT_TIME);
                let _ = conn.flush();
            }
            None
        } else if e.type_ == a.position {
            let ok = !self.files.is_empty() && self.accept;
            // Accept as a copy, and keep sending positions.
            self.send(conn, d[0], a.status, [self.win, if ok { 3 } else { 2 }, 0, 0, if ok { a.copy } else { 0 }]);
            None
        } else if e.type_ == a.leave {
            self.source = None;
            self.files.clear();
            Some(DndEvent::Files(vec![]))
        } else if e.type_ == a.drop {
            let ok = !self.files.is_empty() && self.accept;
            self.send(conn, d[0], a.finished, [self.win, ok as u32, if ok { a.copy } else { 0 }, 0, 0]);
            self.source = None;
            let files = std::mem::take(&mut self.files);
            ok.then_some(DndEvent::Dropped(files))
        } else {
            None
        }
    }

    /// The dragging app answered with the list of files.
    pub fn selection_notify(&mut self, conn: &RustConnection, e: &x11rb::protocol::xproto::SelectionNotifyEvent) -> Option<DndEvent> {
        if e.requestor != self.win || e.property == 0 {
            return None;
        }
        let r = conn.get_property(true, self.win, self.atoms.prop, AtomEnum::ANY, 0, 1 << 20).ok()?.reply().ok()?;
        self.files = paths_of(&String::from_utf8_lossy(&r.value));
        Some(DndEvent::Files(describe(&self.files)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_lists_become_paths() {
        let l = "file:///home/me/My%20Photo.jpg\r\n# a comment\r\nfile://localhost/tmp/b.txt\r\nhttps://example.com/x\r\n";
        assert_eq!(paths_of(l), vec!["/home/me/My Photo.jpg".to_string(), "/tmp/b.txt".to_string()]);
        assert_eq!(kind_of("/a/IMG.JPG", false), "image");
        assert_eq!(kind_of("/a/song.flac", false), "audio");
        assert_eq!(kind_of("/a/dir", true), "folder");
        assert_eq!(kind_of("/a/notes", false), "file");
    }
}
