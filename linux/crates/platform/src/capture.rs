//! Grabbing the screen, the standard way for each session type:
//! - X11: `GetImage` of the root window (every X server).
//! - Wayland (GNOME, KDE, wlroots…): the ScreenCast portal hands over a PipeWire stream of the monitor. The desktop
//!   asks once; the answer is remembered with a restore token, so later shares start without a question.
//!
//! [`Capture`] picks the right one; `grab` always returns the newest frame as BGRX.

/// The screen, from whichever source this session has.
pub enum Capture {
    X11(Box<X11Capture>),
    #[cfg(target_os = "linux")]
    Portal(crate::screencast::PortalCapture),
}

impl Capture {
    /// Opens the screen. On Wayland this may show the desktop's "share your screen" dialog the first time.
    pub fn open() -> Result<Capture, String> {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return crate::screencast::PortalCapture::open().map(Capture::Portal);
        }
        X11Capture::open().map(|c| Capture::X11(Box::new(c)))
    }

    /// Whether screen sharing can work in this session at all (without asking anything).
    pub fn possible() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some() || X11Capture::open().is_ok()
    }

    pub fn size(&self) -> (usize, usize) {
        match self {
            Capture::X11(c) => (c.w, c.h),
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => c.size(),
        }
    }

    /// The newest frame as BGRX and its stride; `None` when there is none (yet).
    pub fn grab(&self) -> Option<(Vec<u8>, usize)> {
        match self {
            Capture::X11(c) => c.grab(),
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => c.grab(),
        }
    }
}

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub struct X11Capture {
    conn: RustConnection,
    root: u32,
    pub w: usize,
    pub h: usize,
}

impl X11Capture {
    pub fn open() -> Result<X11Capture, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Err("Wayland session: screen sharing goes through the ScreenCast portal".into());
        }
        let (conn, n) = x11rb::connect(None).map_err(|e| format!("no X display: {e}"))?;
        let s = &conn.setup().roots[n];
        if s.root_depth != 24 && s.root_depth != 32 {
            return Err(format!("unsupported screen depth {}", s.root_depth));
        }
        let (root, w, h) = (s.root, s.width_in_pixels as usize, s.height_in_pixels as usize);
        Ok(X11Capture { conn, root, w, h })
    }

    /// The whole screen as BGRX, and its stride in bytes.
    pub fn grab(&self) -> Option<(Vec<u8>, usize)> {
        let r = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.w as u16, self.h as u16, u32::MAX).ok()?.reply().ok()?;
        let stride = r.data.len() / self.h.max(1);
        (stride >= self.w * 4).then_some((r.data, stride))
    }
}
