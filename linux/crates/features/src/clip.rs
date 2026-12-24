//! Clipboard text sync (protocol.md §5).
//!
//! - A local copy is sent to every ready session, unless it is what AirBridge itself just put there (echo
//!   suppression), empty, or over 512 KiB.
//! - A received copy is set on the clipboard and remembered, so the clipboard watcher doesn't send it straight back.
//!   There is no relaying: every device talks to every device it syncs with.

use protocol::consts::MAX_CLIP_TEXT;
use protocol::message::{msg, Read};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// What to do with a local clipboard change.
#[derive(Debug, PartialEq)]
pub enum Local {
    /// Send this `clip` message to every ready session.
    Send(Value),
    /// Nothing to send (unchanged, our own write, empty).
    Nothing,
    /// Too big to send; tell the user once.
    TooBig,
}

/// §5.1 limits: an image, and files (how many, how much in all).
pub const MAX_IMAGE: u64 = 25 * 1024 * 1024;
pub const MAX_FILES: usize = 20;
pub const MAX_FILES_TOTAL: u64 = 100 * 1024 * 1024;

/// Copied files may go (§5.1): regular files, at most 20 and 100 MiB together.
pub fn files_ok(sizes: &[u64]) -> bool {
    !sizes.is_empty() && sizes.len() <= MAX_FILES && sizes.iter().sum::<u64>() <= MAX_FILES_TOTAL
}

/// A fingerprint of clipboard media (an image's pixels, a list of files).
pub fn media_key(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[derive(Default)]
pub struct ClipSync {
    /// The last text seen on the clipboard (sent or set), so polling only reacts to changes.
    last: Option<[u8; 32]>,
    /// The same for an image or files (§5.1).
    last_media: Option<[u8; 32]>,
    /// §5: local filter rules, (0 starts with, 1 contains, 2 ends with, text): matching text isn't sent.
    pub filters: Vec<(u8, String)>,
}

/// The text passes the filters (nothing matches).
pub fn passes(filters: &[(u8, String)], text: &str) -> bool {
    !filters.iter().filter(|(_, k)| !k.is_empty()).any(|(kind, k)| match kind {
        0 => text.starts_with(k.as_str()),
        2 => text.ends_with(k.as_str()),
        _ => text.contains(k.as_str()),
    })
}

impl ClipSync {
    /// The clipboard watcher read `text` (call it on every poll; unchanged text is ignored).
    pub fn local(&mut self, text: &str, now_ms: u64) -> Local {
        let h = hash(text);
        if self.last == Some(h) {
            return Local::Nothing;
        }
        self.last = Some(h);
        // Something else was copied: the same picture or files copied again later are a new copy (#65).
        self.last_media = None;
        if text.trim().is_empty() {
            return Local::Nothing;
        }
        if text.len() > MAX_CLIP_TEXT {
            return Local::TooBig;
        }
        if !passes(&self.filters, text) {
            return Local::Nothing;
        }
        Local::Send(msg("clip").str("kind", "text").str("text", text).num("ts", now_ms).build())
    }

    /// The message for what is on the clipboard now, asked for by a device (§5 `clip_request`); `None` when it isn't sent.
    pub fn current(&self, text: &str, now_ms: u64) -> Option<Value> {
        (!text.trim().is_empty() && text.len() <= MAX_CLIP_TEXT && passes(&self.filters, text))
            .then(|| msg("clip").str("kind", "text").str("text", text).num("ts", now_ms).build())
    }

    /// The clipboard holds media with this fingerprint: true when it's a new copy to send (not unchanged, not ours).
    pub fn local_media(&mut self, key: [u8; 32]) -> bool {
        if self.last_media == Some(key) {
            return false;
        }
        self.last_media = Some(key);
        true
    }

    /// AirBridge put media with this fingerprint on the clipboard: not a copy to send back.
    pub fn set_media(&mut self, key: [u8; 32]) {
        self.last_media = Some(key);
    }

    /// A `clip` from a peer: the text to put on the clipboard, or `None` when it isn't one we take.
    pub fn received(&mut self, m: &Value) -> Option<String> {
        if m.t() != Some("clip") || m.s("kind").unwrap_or("text") != "text" {
            return None;
        }
        let text = m.s("text")?;
        if text.is_empty() || text.len() > MAX_CLIP_TEXT {
            return None;
        }
        self.last = Some(hash(text)); // the watcher will see it next: that's not a new copy
        self.last_media = None; // newer than any picture or files: those copied again go out
        Some(text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_copy_is_sent_once() {
        let mut c = ClipSync::default();
        let Local::Send(m) = c.local("hello", 5) else { panic!("not sent") };
        assert_eq!(m.to_string(), r#"{"t":"clip","kind":"text","text":"hello","ts":5}"#);
        assert_eq!(c.local("hello", 6), Local::Nothing, "polling the same text again sends nothing");
        assert!(matches!(c.local("world", 7), Local::Send(_)));
    }

    #[test]
    fn a_copy_from_another_device_goes_out_when_copied_again_later() {
        let mut c = ClipSync::default();
        c.received(&serde_json::json!({"t":"clip","kind":"text","text":"abc","ts":1}));
        assert_eq!(c.local("abc", 2), Local::Nothing, "what came in doesn't go back");
        assert!(matches!(c.local("xyz", 3), Local::Send(_)));
        assert!(matches!(c.local("abc", 4), Local::Send(_)), "copied again after another text: a new copy (#65)");
        let key = media_key(b"picture");
        c.set_media(key);
        assert!(!c.local_media(key), "a picture that came in doesn't go back");
        assert!(matches!(c.local("between", 5), Local::Send(_)));
        assert!(c.local_media(key), "the same picture after a text is a new copy");
        assert!(!c.local_media(key), "but not twice in a row");
    }

    #[test]
    fn the_clipboard_is_answered_under_the_same_rules() {
        let c = ClipSync::default();
        assert_eq!(c.current("hi", 5).unwrap().to_string(), r#"{"t":"clip","kind":"text","text":"hi","ts":5}"#);
        assert!(c.current("  ", 5).is_none());
        assert!(c.current(&"x".repeat(MAX_CLIP_TEXT + 1), 5).is_none());
    }

    #[test]
    fn a_received_copy_is_not_echoed() {
        let mut c = ClipSync::default();
        let set = c.received(&serde_json::json!({"t":"clip","kind":"text","text":"from the phone","ts":1}));
        assert_eq!(set.as_deref(), Some("from the phone"));
        assert_eq!(c.local("from the phone", 2), Local::Nothing, "the watcher sees our own write");
        assert!(matches!(c.local("typed here", 3), Local::Send(_)));
    }

    #[test]
    fn empty_big_and_foreign_clips() {
        let mut c = ClipSync::default();
        assert_eq!(c.local("   ", 1), Local::Nothing);
        assert_eq!(c.local(&"x".repeat(MAX_CLIP_TEXT + 1), 1), Local::TooBig);
        assert_eq!(c.received(&serde_json::json!({"t":"clip","kind":"image"})), None, "images come as transfers (§5.1)");
        assert_eq!(c.received(&serde_json::json!({"t":"clip","kind":"text","text":""})), None);
        assert_eq!(c.received(&serde_json::json!({"t":"clip","text":"no kind means text"})).as_deref(), Some("no kind means text"));
    }

    #[test]
    fn media_is_sent_once_and_never_echoed() {
        let mut c = ClipSync::default();
        let a = media_key(b"pixels");
        assert!(c.local_media(a), "a new copy");
        assert!(!c.local_media(a), "unchanged");
        let b = media_key(b"from the phone");
        c.set_media(b);
        assert!(!c.local_media(b), "what we set isn't sent back");
        assert!(files_ok(&[1, 2]) && !files_ok(&[]) && !files_ok(&[MAX_FILES_TOTAL, 1]) && !files_ok(&[1; 21]));
    }

    #[test]
    fn filtered_text_stays_here() {
        let mut c = ClipSync { filters: vec![(0, "otp:".into()), (1, "password".into()), (2, "@bank".into()), (1, String::new())], ..Default::default() };
        assert_eq!(c.local("otp: 123456", 1), Local::Nothing);
        assert_eq!(c.local("my password is x", 2), Local::Nothing);
        assert_eq!(c.local("me@bank", 3), Local::Nothing);
        assert!(matches!(c.local("hello", 4), Local::Send(_)), "an empty filter matches nothing");
    }
}
