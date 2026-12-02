//! The system clipboard. Wayland compositors with the data-control protocol (KDE, wlroots, …) are used directly;
//! elsewhere (GNOME) it goes through XWayland, whose clipboard the compositor keeps in step with Wayland's.
//! There is no clipboard "changed" signal on every desktop, so the app polls [`Clipboard::text`].

pub struct Clipboard {
    inner: Option<arboard::Clipboard>,
}

impl Clipboard {
    /// Never fails: without a display it simply has nothing (and says so once).
    pub fn new() -> Clipboard {
        match arboard::Clipboard::new() {
            Ok(c) => Clipboard { inner: Some(c) },
            Err(e) => {
                eprintln!("airbridge: no clipboard ({e}); clipboard sync is off");
                Clipboard { inner: None }
            }
        }
    }

    pub fn available(&self) -> bool {
        self.inner.is_some()
    }

    /// The text on the clipboard now; `None` for none or non-text content.
    pub fn text(&mut self) -> Option<String> {
        self.inner.as_mut()?.get_text().ok()
    }

    pub fn set_text(&mut self, text: &str) -> bool {
        self.inner.as_mut().is_some_and(|c| c.set_text(text.to_owned()).is_ok())
    }
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new()
    }
}
