//! Grabbing the screen. X11: `GetImage` of the root window (every X server). Wayland: the ScreenCast portal with
//! PipeWire (next).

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
