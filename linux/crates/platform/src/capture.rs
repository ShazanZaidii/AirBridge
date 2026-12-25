//! Grabbing the screen, the standard way for each session type:
//! - X11: MIT-SHM `ShmGetImage` of the root window with transparent fallback to `GetImage`.
//! - Wayland (GNOME, KDE, wlroots…): the ScreenCast portal hands over a PipeWire stream of the monitor. The desktop
//!   asks once; the answer is remembered with a restore token, so later shares start without a question.
//!
//! [`Capture`] picks the right one; `grab` returns the newest [`FrameBuf`] zero-copy via `Arc`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A captured raw 32-bit screen frame. `rgbx` is true when bytes are RGBX/RGBA instead of BGRX/BGRA.
pub struct FrameBuf {
    pub data: Vec<u8>,
    pub stride: usize,
    pub width: usize,
    pub height: usize,
    pub rgbx: bool,
}

/// The screen, from whichever source this session has.
pub enum Capture {
    X11(Box<X11Capture>),
    #[cfg(target_os = "linux")]
    Portal(crate::screencast::PortalCapture),
}

impl Capture {
    /// Opens the screen at the default frame rate cap (60 fps).
    pub fn open() -> Result<Capture, String> {
        Self::open_fps(60)
    }

    /// Opens the screen targeting up to `fps` frames per second (on Wayland, negotiated with PipeWire).
    pub fn open_fps(fps: u32) -> Result<Capture, String> {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return crate::screencast::PortalCapture::open(fps).map(Capture::Portal);
        }
        let _ = fps;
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

    /// The newest frame; `None` when there is none (yet).
    pub fn grab(&self) -> Option<Arc<FrameBuf>> {
        match self {
            Capture::X11(c) => c.grab(),
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => c.grab(),
        }
    }

    /// Waits up to `timeout` for a frame newer than `last_seq`. On X11 this immediately performs one grab.
    pub fn grab_wait(&self, last_seq: u64, timeout: Duration) -> Option<(Arc<FrameBuf>, u64)> {
        match self {
            Capture::X11(c) => c.grab().map(|f| (f, last_seq.wrapping_add(1))),
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => c.grab_wait(last_seq, timeout),
        }
    }
}

use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as _, CursorNotifyMask};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

#[cfg(target_os = "linux")]
struct ShmBuf {
    seg: u32,
    ptr: *mut u8,
    len: usize,
}

#[cfg(target_os = "linux")]
unsafe impl Send for ShmBuf {}

#[cfg(target_os = "linux")]
fn open_shm(conn: &RustConnection, w: usize, h: usize) -> Option<ShmBuf> {
    use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
    use rustix::mm::{mmap, munmap, MapFlags, ProtFlags};
    use x11rb::protocol::shm::ConnectionExt as _;

    let ver = conn.shm_query_version().ok()?.reply().ok()?;
    if ver.major_version < 1 || (ver.major_version == 1 && ver.minor_version < 2) {
        return None;
    }
    let len = w.checked_mul(h)?.checked_mul(4)?;
    if len == 0 {
        return None;
    }
    let fd = memfd_create("airbridge-x11-shm", MemfdFlags::CLOEXEC).ok()?;
    ftruncate(&fd, len as u64).ok()?;
    let ptr = unsafe { mmap(std::ptr::null_mut(), len, ProtFlags::READ | ProtFlags::WRITE, MapFlags::SHARED, &fd, 0).ok()? };
    let seg = match conn.generate_id() {
        Ok(id) => id,
        Err(_) => {
            unsafe { let _ = munmap(ptr, len); }
            return None;
        }
    };
    if conn.shm_attach_fd(seg, fd, false).ok().and_then(|c| c.check().ok()).is_none() {
        unsafe { let _ = munmap(ptr, len); }
        return None;
    }
    Some(ShmBuf { seg, ptr: ptr.cast::<u8>(), len })
}

struct X11GrabState {
    #[cfg(target_os = "linux")]
    shm: Option<ShmBuf>,
    spare: Option<Arc<FrameBuf>>,
    atoms: HashMap<u32, String>,
}

pub struct X11Capture {
    conn: RustConnection,
    root: u32,
    pub w: usize,
    pub h: usize,
    /// The X server can hand out the cursor image / events (XFixes): GetImage leaves the pointer out.
    cursor: bool,
    /// Draw the pointer into frames (else the viewer shows its shape itself).
    draw: std::sync::atomic::AtomicBool,
    /// The current cursor's name.
    name: Mutex<Option<String>>,
    grab_state: Mutex<X11GrabState>,
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(shm) = self.grab_state.get_mut().ok().and_then(|s| s.shm.take()) {
            use x11rb::protocol::shm::ConnectionExt as _;
            let _ = self.conn.shm_detach(shm.seg);
            let _ = self.conn.flush();
            unsafe {
                let _ = rustix::mm::munmap(shm.ptr.cast(), shm.len);
            }
        }
    }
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
        if cursor {
            let _ = conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR);
        }
        #[cfg(target_os = "linux")]
        let shm = open_shm(&conn, w, h);
        let grab_state = Mutex::new(X11GrabState {
            #[cfg(target_os = "linux")]
            shm,
            spare: None,
            atoms: HashMap::new(),
        });
        Ok(X11Capture { conn, root, w, h, cursor, draw: true.into(), name: Default::default(), grab_state })
    }

    fn fallback_get_image(&self) -> Option<(Vec<u8>, usize)> {
        let r = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.w as u16, self.h as u16, u32::MAX).ok()?.reply().ok()?;
        let stride = r.data.len() / self.h.max(1);
        if stride < self.w * 4 {
            return None;
        }
        Some((r.data, stride))
    }

    /// The whole screen as BGRX in a reusable [`FrameBuf`].
    pub fn grab(&self) -> Option<Arc<FrameBuf>> {
        let mut st = self.grab_state.lock().unwrap();
        let X11GrabState {
            #[cfg(target_os = "linux")]
            shm,
            spare,
            atoms,
        } = &mut *st;
        let (mut px, stride) = {
            #[cfg(target_os = "linux")]
            let shm_frame = if let Some(shm) = shm.as_ref() {
                use x11rb::protocol::shm::ConnectionExt as _;
                self.conn
                    .shm_get_image(self.root, 0, 0, self.w as u16, self.h as u16, u32::MAX, ImageFormat::Z_PIXMAP.into(), shm.seg, 0)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| {
                        let got = (r.size as usize).min(shm.len);
                        let stride = got / self.h.max(1);
                        let need = stride.saturating_mul(self.h);
                        if stride < self.w * 4 || need == 0 || got < need {
                            return None;
                        }
                        let mut buf = spare
                            .take()
                            .and_then(|a| Arc::try_unwrap(a).ok())
                            .map(|mut fb| {
                                fb.data.resize(need, 0);
                                fb.data
                            })
                            .unwrap_or_else(|| vec![0u8; need]);
                        let src = unsafe { std::slice::from_raw_parts(shm.ptr, need) };
                        buf.copy_from_slice(src);
                        Some((buf, stride))
                    })
            } else {
                None
            };
            #[cfg(not(target_os = "linux"))]
            let shm_frame: Option<(Vec<u8>, usize)> = None;

            match shm_frame {
                Some(v) => v,
                None => self.fallback_get_image()?,
            }
        };

        if self.cursor {
            if self.draw.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(c) = self.conn.xfixes_get_cursor_image_and_name().ok().and_then(|c| c.reply().ok()) {
                    *self.name.lock().unwrap() = Some(String::from_utf8_lossy(&c.name).into_owned());
                    let pos = (c.x as i32 - c.xhot as i32, c.y as i32 - c.yhot as i32);
                    draw_cursor(&mut px, self.w, self.h, stride, pos, c.width as usize, c.height as usize, &c.cursor_image);
                }
            } else {
                // Skip fetching cursor pixels when the viewer draws its own pointer; read lightweight XFixes events.
                let mut latest_atom = None;
                while let Ok(Some(ev)) = self.conn.poll_for_event() {
                    if let Event::XfixesCursorNotify(c) = ev {
                        latest_atom = Some(c.name);
                    }
                }
                if let Some(atom) = latest_atom {
                    if atom == 0 {
                        *self.name.lock().unwrap() = Some(String::new());
                    } else {
                        let resolved = if let Some(cached) = atoms.get(&atom) {
                            cached.clone()
                        } else {
                            let s = self
                                .conn
                                .get_atom_name(atom)
                                .ok()
                                .and_then(|c| c.reply().ok())
                                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                                .unwrap_or_default();
                            atoms.insert(atom, s.clone());
                            s
                        };
                        *self.name.lock().unwrap() = Some(resolved);
                    }
                }
            }
        }

        let fb = Arc::new(FrameBuf { data: px, stride, width: self.w, height: self.h, rgbx: false });
        // Once the caller drops its Arc after converting this frame, strong_count drops to 1 and the next grab reuses it.
        *spare = Some(Arc::clone(&fb));
        Some(fb)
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
