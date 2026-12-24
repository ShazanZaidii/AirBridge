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

    /// Whether the pointer is drawn into frames (off when the viewer shows the shape with its own pointer).
    pub fn set_draw_cursor(&self, on: bool) {
        match self {
            Capture::X11(c) => c.draw.store(on, std::sync::atomic::Ordering::Relaxed),
            #[cfg(target_os = "linux")]
            Capture::Portal(_) => {} // the portal embeds the pointer by itself
        }
    }

    /// The name of the cursor the desktop shows right now ("xterm", "hand2", "left_side"…), when the session says.
    pub fn cursor_name(&self) -> Option<String> {
        match self {
            Capture::X11(c) => c.name.lock().unwrap().clone(),
            #[cfg(target_os = "linux")]
            Capture::Portal(_) => None,
        }
    }

    /// A number that changes with every new frame, when the source can tell (the portal); `None` for X11, where every
    /// grab reads the screen anew.
    pub fn seq(&self) -> Option<u64> {
        match self {
            Capture::X11(_) => None,
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => Some(c.seq()),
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
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub struct X11Capture {
    conn: RustConnection,
    root: u32,
    pub w: usize,
    pub h: usize,
    /// The X server can hand out the cursor image (XFixes): GetImage leaves the pointer out, so it is drawn in.
    cursor: bool,
    /// Draw the pointer into frames (else the viewer shows its shape itself).
    draw: std::sync::atomic::AtomicBool,
    /// The current cursor's name, read with every grab.
    name: std::sync::Mutex<Option<String>>,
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
        let cursor = conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some();
        Ok(X11Capture { conn, root, w, h, cursor, draw: true.into(), name: Default::default() })
    }

    /// The whole screen as BGRX, and its stride in bytes.
    pub fn grab(&self) -> Option<(Vec<u8>, usize)> {
        let r = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.w as u16, self.h as u16, u32::MAX).ok()?.reply().ok()?;
        let stride = r.data.len() / self.h.max(1);
        if stride < self.w * 4 {
            return None;
        }
        let mut px = r.data;
        if self.cursor {
            if let Some(c) = self.conn.xfixes_get_cursor_image_and_name().ok().and_then(|c| c.reply().ok()) {
                *self.name.lock().unwrap() = Some(String::from_utf8_lossy(&c.name).into_owned());
                if self.draw.load(std::sync::atomic::Ordering::Relaxed) {
                    let pos = (c.x as i32 - c.xhot as i32, c.y as i32 - c.yhot as i32);
                    draw_cursor(&mut px, self.w, self.h, stride, pos, c.width as usize, c.height as usize, &c.cursor_image);
                }
            }
        }
        Some((px, stride))
    }
}

/// Blends a cursor (premultiplied ARGB, as XFixes and most cursor APIs hand it out) onto a BGRX frame at `pos`
/// (its top-left corner), clipped to the frame.
#[allow(clippy::too_many_arguments)]
pub fn draw_cursor(px: &mut [u8], w: usize, h: usize, stride: usize, pos: (i32, i32), cw: usize, ch: usize, argb: &[u32]) {
    for cy in 0..ch {
        let y = pos.1 + cy as i32;
        if y < 0 || y >= h as i32 {
            continue;
        }
        for cx in 0..cw {
            let x = pos.0 + cx as i32;
            if x < 0 || x >= w as i32 {
                continue;
            }
            let Some(&p) = argb.get(cy * cw + cx) else { return };
            let a = p >> 24;
            if a == 0 {
                continue;
            }
            let o = y as usize * stride + x as usize * 4;
            let inv = 255 - a;
            for (i, shift) in [(0, 0), (1, 8), (2, 16)] {
                let src = (p >> shift) & 0xFF;
                px[o + i] = (src + (px[o + i] as u32 * inv + 127) / 255).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_blends_and_clips() {
        let (w, h, stride) = (4usize, 2usize, 16usize);
        let mut px = vec![100u8; stride * h];
        // 2×1 cursor: opaque white, then half-transparent black (premultiplied: colour 0, alpha 128).
        let cur = [0xFFFF_FFFFu32, 0x8000_0000];
        draw_cursor(&mut px, w, h, stride, (3, 1), 2, 1, &cur);
        let o = stride + 3 * 4;
        assert_eq!(&px[o..o + 3], &[255, 255, 255], "opaque pixel replaces");
        assert_eq!(px[0], 100, "untouched elsewhere");
        let mut px2 = vec![200u8; stride * h];
        draw_cursor(&mut px2, w, h, stride, (0, 0), 2, 1, &cur);
        assert_eq!(px2[4], 100, "half black over 200 is 100");
        draw_cursor(&mut px2, w, h, stride, (-5, -5), 2, 1, &cur); // entirely off screen: no panic
    }
}
