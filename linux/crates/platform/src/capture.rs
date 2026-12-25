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

/// One active display reported by the desktop (X11 RandR monitors, sorted left-to-right).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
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
        Self::open_fps_display(fps, None)
    }

    /// Opens the screen targeting up to `fps` frames per second and optionally a specific display (`display_id`).
    pub fn open_fps_display(fps: u32, display_id: Option<&str>) -> Result<Capture, String> {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let _ = display_id;
            return crate::screencast::PortalCapture::open(fps).map(Capture::Portal);
        }
        let _ = fps;
        X11Capture::open_display(display_id).map(|c| Capture::X11(Box::new(c)))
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

    /// Active displays sorted left-to-right (X11 RandR); empty on single-stream Wayland ScreenCast portal.
    pub fn displays(&self) -> &[DisplayInfo] {
        match self {
            Capture::X11(c) => &c.displays,
            #[cfg(target_os = "linux")]
            Capture::Portal(_) => &[],
        }
    }

    /// The id of the display being captured, when known.
    pub fn display_id(&self) -> Option<&str> {
        match self {
            Capture::X11(c) => c.display_id.as_deref(),
            #[cfg(target_os = "linux")]
            Capture::Portal(_) => None,
        }
    }

    /// The captured display's bounds `(x, y, w, h)` in desktop pixel coordinates.
    pub fn capture_bounds(&self) -> (i32, i32, u32, u32) {
        match self {
            Capture::X11(c) => (c.ox, c.oy, c.w as u32, c.h as u32),
            #[cfg(target_os = "linux")]
            Capture::Portal(c) => {
                let (w, h) = c.size();
                (0, 0, w as u32, h as u32)
            }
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
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xfixes::{ConnectionExt as _, CursorNotifyMask};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

#[derive(Debug, Clone)]
struct MonitorCandidate {
    info: DisplayInfo,
    primary: bool,
}

/// Enumerates active RandR monitors sorted left-to-right by `(x, y)` (tie-breaking by `id`).
fn enumerate_monitors(conn: &RustConnection, root: u32) -> Vec<MonitorCandidate> {
    let Ok(ver) = conn.randr_query_version(1, 5).ok().and_then(|c| c.reply().ok()).ok_or(()) else {
        return Vec::new();
    };
    if ver.major_version < 1 || (ver.major_version == 1 && ver.minor_version < 5) {
        return Vec::new();
    }
    let Some(reply) = conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen_ids: HashMap<String, usize> = HashMap::new();
    for (idx, m) in reply.monitors.into_iter().enumerate() {
        if m.width == 0 || m.height == 0 {
            continue;
        }
        let atom_name = if m.name != 0 {
            conn.get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).trim().to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let display_name = if atom_name.is_empty() { format!("Display {}", idx + 1) } else { atom_name.clone() };
        let base_id = if atom_name.is_empty() { format!("monitor-{}", idx + 1) } else { atom_name };
        let count = seen_ids.entry(base_id.clone()).or_insert(0);
        *count += 1;
        let id = if *count == 1 { base_id } else { format!("{base_id}-{count}") };
        out.push(MonitorCandidate {
            info: DisplayInfo {
                id,
                name: display_name,
                x: m.x as i32,
                y: m.y as i32,
                w: m.width as u32,
                h: m.height as u32,
            },
            primary: m.primary,
        });
    }
    sort_monitors(&mut out);
    out
}

fn sort_monitors(monitors: &mut [MonitorCandidate]) {
    monitors.sort_by(|a, b| a.info.x.cmp(&b.info.x).then_with(|| a.info.y.cmp(&b.info.y)).then_with(|| a.info.id.cmp(&b.info.id)));
}

/// Picks the target monitor: explicit `display_id` if present, else monitor containing `cursor`, else primary, else first.
fn select_monitor<'a>(monitors: &'a [MonitorCandidate], display_id: Option<&str>, cursor: Option<(i32, i32)>) -> Option<&'a DisplayInfo> {
    if let Some(req) = display_id.filter(|s| !s.is_empty()) {
        if let Some(m) = monitors.iter().find(|m| m.info.id == req) {
            return Some(&m.info);
        }
    }
    if let Some((cx, cy)) = cursor {
        if let Some(m) = monitors.iter().find(|m| {
            cx >= m.info.x
                && cy >= m.info.y
                && cx < m.info.x.saturating_add(m.info.w as i32)
                && cy < m.info.y.saturating_add(m.info.h as i32)
        }) {
            return Some(&m.info);
        }
    }
    monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).map(|m| &m.info)
}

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
    ox: i32,
    oy: i32,
    pub w: usize,
    pub h: usize,
    displays: Vec<DisplayInfo>,
    display_id: Option<String>,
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
        Self::open_display(None)
    }

    pub fn open_display(display_id: Option<&str>) -> Result<X11Capture, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Err("Wayland session: screen sharing goes through the ScreenCast portal".into());
        }
        let (conn, n) = x11rb::connect(None).map_err(|e| format!("no X display: {e}"))?;
        let s = &conn.setup().roots[n];
        if s.root_depth != 24 && s.root_depth != 32 {
            return Err(format!("unsupported screen depth {}", s.root_depth));
        }
        let (root, root_w, root_h) = (s.root, s.width_in_pixels as usize, s.height_in_pixels as usize);
        let monitors = enumerate_monitors(&conn, root);
        let pointer = conn
            .query_pointer(root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (r.root_x as i32, r.root_y as i32));
        let chosen = select_monitor(&monitors, display_id, pointer).cloned();
        let displays: Vec<DisplayInfo> = monitors.into_iter().map(|m| m.info).collect();
        let (ox, oy, w, h, selected_id) = match chosen {
            Some(m) => {
                // Clamp monitor rect within the root window so GetImage/ShmGetImage never fails with BadMatch.
                let x0 = m.x.clamp(0, root_w.saturating_sub(1) as i32);
                let y0 = m.y.clamp(0, root_h.saturating_sub(1) as i32);
                let max_w = root_w.saturating_sub(x0 as usize);
                let max_h = root_h.saturating_sub(y0 as usize);
                let cw = (m.w as usize).min(max_w);
                let ch = (m.h as usize).min(max_h);
                if cw > 0 && ch > 0 {
                    (x0, y0, cw, ch, Some(m.id))
                } else {
                    (0, 0, root_w, root_h, None)
                }
            }
            None => (0, 0, root_w, root_h, None),
        };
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
        Ok(X11Capture { conn, root, ox, oy, w, h, displays, display_id: selected_id, cursor, draw: true.into(), name: Default::default(), grab_state })
    }

    fn fallback_get_image(&self) -> Option<(Vec<u8>, usize)> {
        let r = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.root, self.ox as i16, self.oy as i16, self.w as u16, self.h as u16, u32::MAX)
            .ok()?
            .reply()
            .ok()?;
        let stride = r.data.len() / self.h.max(1);
        if stride < self.w * 4 {
            return None;
        }
        Some((r.data, stride))
    }

    /// The captured display as BGRX in a reusable [`FrameBuf`].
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
                    .shm_get_image(self.root, self.ox as i16, self.oy as i16, self.w as u16, self.h as u16, u32::MAX, ImageFormat::Z_PIXMAP.into(), shm.seg, 0)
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
                    let pos = (c.x as i32 - self.ox - c.xhot as i32, c.y as i32 - self.oy - c.yhot as i32);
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

    #[test]
    fn monitors_sort_left_to_right_and_select_with_fallbacks() {
        let mut mons = vec![
            MonitorCandidate {
                info: DisplayInfo { id: "HDMI-1".into(), name: "HDMI-1".into(), x: 1920, y: 0, w: 2560, h: 1440 },
                primary: false,
            },
            MonitorCandidate {
                info: DisplayInfo { id: "DP-1".into(), name: "DP-1".into(), x: 0, y: 0, w: 1920, h: 1080 },
                primary: true,
            },
        ];
        sort_monitors(&mut mons);
        assert_eq!(mons[0].info.id, "DP-1");
        assert_eq!(mons[1].info.id, "HDMI-1");

        // Explicit displayId wins.
        assert_eq!(select_monitor(&mons, Some("HDMI-1"), Some((100, 100))).unwrap().id, "HDMI-1");
        // Missing/unplugged displayId falls back to monitor under cursor.
        assert_eq!(select_monitor(&mons, Some("DP-9"), Some((2200, 500))).unwrap().id, "HDMI-1");
        // No cursor hit falls back to primary.
        assert_eq!(select_monitor(&mons, None, None).unwrap().id, "DP-1");
    }
}
