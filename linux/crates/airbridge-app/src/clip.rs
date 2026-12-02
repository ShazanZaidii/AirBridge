//! Clipboard sync (§5) on its own thread: polls the clipboard, sends new copies out, and sets copies that arrive.
//! The decisions (what's new, what's an echo, size limits) are `airbridge_features::clip`.

use airbridge_features::clip::{ClipSync, Local};
use airbridge_platform::clipboard::Clipboard;
use serde_json::Value;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
use tokio::sync::mpsc;

const POLL: Duration = Duration::from_millis(400);

/// Feeds received `clip` messages to the clipboard thread.
pub struct ClipHandle {
    to_thread: std_mpsc::Sender<Value>,
}

impl ClipHandle {
    pub fn received(&self, m: Value) {
        let _ = self.to_thread.send(m);
    }
}

/// Starts the thread. Local copies come out of `outgoing` as `clip` messages for every ready session.
pub fn start(outgoing: mpsc::UnboundedSender<Value>) -> ClipHandle {
    let (to_thread, from_app) = std_mpsc::channel::<Value>();
    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let mut board = Clipboard::new();
            if !board.available() {
                return;
            }
            let mut sync = ClipSync::default();
            // What is on the clipboard at start isn't a new copy.
            if let Some(t) = board.text() {
                let _ = sync.local(&t, 0);
            }
            loop {
                match from_app.recv_timeout(POLL) {
                    Ok(m) => {
                        if let Some(text) = sync.received(&m) {
                            board.set_text(&text);
                        }
                    }
                    Err(std_mpsc::RecvTimeoutError::Timeout) => {
                        if let Some(t) = board.text() {
                            match sync.local(&t, now_ms()) {
                                Local::Send(m) => {
                                    let _ = outgoing.send(m);
                                }
                                Local::TooBig => eprintln!("airbridge: copied text is over 512 KiB, not sent"),
                                Local::Nothing => {}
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

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
