//! Clipboard sync (§5, §5.1) on its own thread: polls the clipboard, sends new copies out (text as `clip`, copied files
//! or an image as a clipboard transfer), and puts what arrives on the clipboard. The decisions (what's new, what's an
//! echo, the limits) are `features::clip`.

use features::clip::{files_ok, media_key, ClipSync, Local, MAX_IMAGE};
use platform::clipboard::Clipboard;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
use tokio::sync::mpsc;

const POLL: Duration = Duration::from_millis(400);
/// Images are read less often (reading one means converting it).
const IMAGE_EVERY: u32 = 3;

/// A local copy to send.
pub enum Out {
    /// A `clip` message for every ready session that takes text.
    Text(Value),
    /// Files (or the image, saved as a PNG) for every ready session that takes clipboard media.
    Files(Vec<PathBuf>),
}

enum In {
    Text(Value),
    /// The filters changed in Settings.
    Reload,
    /// Received clipboard content: (file, mime) each.
    Media(Vec<(PathBuf, String)>),
}

/// Feeds what arrives to the clipboard thread.
#[derive(Clone)]
pub struct ClipHandle {
    to_thread: std_mpsc::Sender<In>,
}

impl ClipHandle {
    pub fn received(&self, m: Value) {
        let _ = self.to_thread.send(In::Text(m));
    }
    /// The clipboard filters changed.
    pub fn reload(&self) {
        let _ = self.to_thread.send(In::Reload);
    }
    /// A clipboard transfer finished: put it on the clipboard.
    pub fn media(&self, items: Vec<(PathBuf, String)>) {
        let _ = self.to_thread.send(In::Media(items));
    }
}

/// The key for a list of files: their paths, sizes and change times.
fn files_key(paths: &[PathBuf]) -> [u8; 32] {
    let mut s = String::new();
    for p in paths {
        let m = std::fs::metadata(p).ok();
        let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        s.push_str(&format!("{}\0{}\0{t}\n", p.display(), m.map_or(0, |m| m.len())));
    }
    media_key(s.as_bytes())
}

/// The clipboard image as a PNG in the cache, for sending.
fn save_png(w: usize, h: usize, rgba: &[u8]) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?.join("airbridge/copied");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("clipboard.png");
    let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba.to_vec())?;
    img.save_with_format(&path, image::ImageFormat::Png).ok()?;
    Some(path)
}

/// Starts the thread. Local copies come out of `outgoing`.
pub fn start(outgoing: mpsc::UnboundedSender<Out>) -> ClipHandle {
    let (to_thread, from_app) = std_mpsc::channel::<In>();
    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let mut board = Clipboard::new();
            if !board.available() {
                return;
            }
            let mut sync = ClipSync::default();
            sync.filters = crate::settings::load(&net::store::default_dir()).clip_filters;
            // What is on the clipboard at start isn't a new copy.
            if let Some(t) = board.text() {
                let _ = sync.local(&t, 0);
            }
            let files = board.files();
            if !files.is_empty() {
                sync.set_media(files_key(&files));
            } else if let Some((_, _, px)) = board.image() {
                sync.set_media(media_key(&px));
            }
            let mut tick = 0u32;
            loop {
                match from_app.recv_timeout(POLL) {
                    Ok(In::Text(m)) => {
                        if let Some(text) = sync.received(&m) {
                            board.set_text(&text);
                        }
                    }
                    Ok(In::Media(items)) => set_media(&mut board, &mut sync, items),
                    Ok(In::Reload) => sync.filters = crate::settings::load(&net::store::default_dir()).clip_filters,
                    Err(std_mpsc::RecvTimeoutError::Timeout) => {
                        tick = tick.wrapping_add(1);
                        // §5.1: files first, then text, then an image (rich copies carry text and a picture).
                        let files = board.files();
                        if !files.is_empty() {
                            if sync.local_media(files_key(&files)) {
                                let sizes: Vec<u64> = files.iter().filter_map(|p| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())).collect();
                                if sizes.len() == files.len() && files_ok(&sizes) {
                                    let _ = outgoing.send(Out::Files(files));
                                } else {
                                    eprintln!("airbridge: copied files not sent (folders, over 20 files or over 100 MB)");
                                }
                            }
                            continue;
                        }
                        if let Some(t) = board.text() {
                            match sync.local(&t, now_ms()) {
                                Local::Send(m) => {
                                    let _ = outgoing.send(Out::Text(m));
                                }
                                Local::TooBig => eprintln!("airbridge: copied text is over 512 KiB, not sent"),
                                Local::Nothing => {}
                            }
                            continue;
                        }
                        if tick % IMAGE_EVERY == 0 {
                            if let Some((w, h, px)) = board.image() {
                                if sync.local_media(media_key(&px)) {
                                    match save_png(w, h, &px) {
                                        Some(p) if std::fs::metadata(&p).map_or(0, |m| m.len()) <= MAX_IMAGE => {
                                            let _ = outgoing.send(Out::Files(vec![p]));
                                        }
                                        _ => eprintln!("airbridge: copied image not sent (over 25 MB or unreadable)"),
                                    }
                                }
                            }
                        }
                    }
                    Err(std_mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .expect("clipboard thread");
    ClipHandle { to_thread }
}

/// §5.1: one image becomes an image on the clipboard, anything else a list of files; remembered so it isn't sent back.
fn set_media(board: &mut Clipboard, sync: &mut ClipSync, items: Vec<(PathBuf, String)>) {
    if let [(path, mime)] = &items[..] {
        if mime.starts_with("image/") {
            if let Some(img) = image::open(path).ok().map(|i| i.to_rgba8()) {
                let (w, h) = (img.width() as usize, img.height() as usize);
                let px = img.into_raw();
                sync.set_media(media_key(&px));
                board.set_image(w, h, px);
                return;
            }
        }
    }
    let paths: Vec<PathBuf> = items.into_iter().map(|(p, _)| p).collect();
    sync.set_media(files_key(&paths));
    board.set_files(&paths);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
