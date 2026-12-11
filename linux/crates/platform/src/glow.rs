//! The glow on a screen edge while a push through it charges (like the Mac's edge indicator): a thin bar along the
//! device's part of the edge, filling from the middle as the push builds, gone when it crosses or fades. It never takes
//! clicks or focus.
//!
//! - X11: an override-redirect window (translucent where a compositor runs), clicks pass through (XFixes input shape).
//! - Wayland: a layer-shell overlay surface (KDE, Sway, Hyprland and other wlroots desktops). GNOME offers no overlay
//!   to apps, so there the X11 window is drawn through XWayland instead (Mutter places override-redirect windows where
//!   they ask and keeps them on top).

use crate::edges::{glow_rects, Side};
use std::sync::mpsc;
use std::time::Duration;

/// Bar thickness in pixels.
const THICK: f64 = 5.0;
/// Premultiplied ARGB: the dim bar and its bright fill (white, the app's monochrome look).
const DIM: u32 = 0x4D4D_4D4D;
const BRIGHT: u32 = 0xF0F0_F0F0;

pub struct Glow {
    tx: mpsc::Sender<(Side, f64, f64, f64)>,
}

impl Glow {
    /// None when this desktop can't show one (no display, or GNOME without XWayland).
    pub fn start(screen: (f64, f64)) -> Option<Glow> {
        let (tx, rx) = mpsc::channel();
        let (ok_tx, ok_rx) = mpsc::channel();
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        std::thread::Builder::new()
            .name("edge-glow".into())
            .spawn(move || {
                if wayland {
                    #[cfg(target_os = "linux")]
                    if let Some(rx) = wl::run(rx, ok_tx.clone(), screen) {
                        // No layer shell (GNOME): through XWayland, when it's there.
                        if std::env::var_os("DISPLAY").is_some() {
                            x11::run(rx, ok_tx, screen);
                        } else {
                            let _ = ok_tx.send(false);
                        }
                    }
                } else {
                    x11::run(rx, ok_tx, screen);
                }
            })
            .ok()?;
        ok_rx.recv_timeout(Duration::from_secs(3)).ok().filter(|ok| *ok).map(|_| Glow { tx })
    }

    /// Show the bar on `side` over `from..to`, filled to `level`; 0 hides it.
    pub fn show(&self, side: Side, from: f64, to: f64, level: f64) {
        let _ = self.tx.send((side, from, to, level));
    }

    /// The desktop changed size (Wayland learns it late).
    pub fn resize(&self, w: f64, h: f64) {
        let _ = self.tx.send((Side::Left, w, h, -1.0));
    }
}

mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::SK;
    use x11rb::protocol::xfixes::ConnectionExt as _;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, Rectangle, StackMode, VisualClass, WindowClass};
    use x11rb::protocol::Event;

    pub fn run(rx: mpsc::Receiver<(Side, f64, f64, f64)>, ok: mpsc::Sender<bool>, mut screen: (f64, f64)) {
        let Ok((conn, n)) = x11rb::connect(None) else {
            let _ = ok.send(false);
            return;
        };
        let s = &conn.setup().roots[n];
        let root = s.root;
        // A 32-bit visual for translucency (a compositor blends it); else the screen's own.
        let argb = s.allowed_depths.iter().filter(|d| d.depth == 32).flat_map(|d| d.visuals.iter()).find(|v| v.class == VisualClass::TRUE_COLOR).map(|v| v.visual_id);
        let (depth, visual) = match argb {
            Some(v) => (32, v),
            None => (s.root_depth, s.root_visual),
        };
        let Some(win) = (|| {
            let cmap = conn.generate_id().ok()?;
            conn.create_colormap(x11rb::protocol::xproto::ColormapAlloc::NONE, cmap, root, visual).ok()?;
            let win = conn.generate_id().ok()?;
            let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0).border_pixel(0).colormap(cmap).event_mask(EventMask::EXPOSURE);
            conn.create_window(depth, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, visual, &aux).ok()?;
            // Clicks go through to whatever is under the bar.
            if conn.xfixes_query_version(5, 0).ok()?.reply().is_ok() {
                let region = conn.generate_id().ok()?;
                conn.xfixes_create_region(region, &[]).ok()?;
                conn.xfixes_set_window_shape_region(win, SK::INPUT, 0, 0, region).ok()?;
                conn.xfixes_destroy_region(region).ok()?;
            }
            conn.flush().ok()?;
            Some(win)
        })() else {
            let _ = ok.send(false);
            return;
        };
        let gc = conn.generate_id().unwrap_or(0);
        let _ = conn.create_gc(gc, win, &CreateGCAux::new());
        let _ = ok.send(true);
        let mut shown: Option<(Side, f64, f64, f64)> = None;
        let draw = |g: (Side, f64, f64, f64), screen: (f64, f64)| {
            let ((x, y, w, h), (fx, fy, fw, fh)) = glow_rects(g.0, g.1, g.2, g.3, screen, THICK);
            let _ = conn.configure_window(win, &ConfigureWindowAux::new().x(x).y(y).width(w).height(h).stack_mode(StackMode::ABOVE));
            let _ = conn.map_window(win);
            let _ = conn.change_gc(gc, &x11rb::protocol::xproto::ChangeGCAux::new().foreground(DIM));
            let _ = conn.poly_fill_rectangle(win, gc, &[Rectangle { x: 0, y: 0, width: w as u16, height: h as u16 }]);
            let _ = conn.change_gc(gc, &x11rb::protocol::xproto::ChangeGCAux::new().foreground(BRIGHT));
            let _ = conn.poly_fill_rectangle(win, gc, &[Rectangle { x: fx as i16, y: fy as i16, width: fw as u16, height: fh as u16 }]);
            let _ = conn.flush();
        };
        loop {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok((_, w, h, l)) if l < 0.0 => screen = (w, h),
                Ok(g) if g.3 <= 0.0 => {
                    shown = None;
                    let _ = conn.unmap_window(win);
                    let _ = conn.flush();
                }
                Ok(g) => {
                    shown = Some(g);
                    draw(g, screen);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            // Mapped late or uncovered: draw again.
            while let Ok(Some(ev)) = conn.poll_for_event() {
                if let (Event::Expose(_), Some(g)) = (ev, shown) {
                    draw(g, screen);
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod wl {
    use super::*;
    use std::io::Write;
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{wl_buffer, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

    #[derive(Default)]
    struct State {
        configured: Option<u32>,
    }

    /// Gives the receiver back when this compositor has no layer shell (GNOME), for another way to draw.
    pub fn run(rx: mpsc::Receiver<(Side, f64, f64, f64)>, ok: mpsc::Sender<bool>, mut screen: (f64, f64)) -> Option<mpsc::Receiver<(Side, f64, f64, f64)>> {
        let Some((conn, mut queue, globals)) = Connection::connect_to_env().ok().and_then(|c| registry_queue_init::<State>(&c).ok().map(|(g, q)| (c, q, g))) else {
            return Some(rx);
        };
        let qh = queue.handle();
        let (Ok(compositor), Ok(shm), Ok(shell)) = (
            globals.bind::<wl_compositor::WlCompositor, _, _>(&qh, 4..=6, ()),
            globals.bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ()),
            globals.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(&qh, 1..=4, ()),
        ) else {
            return Some(rx); // GNOME: no layer shell
        };
        let _ = ok.send(true);
        let mut state = State::default();
        // One surface per shown glow; replaced when the side or size changes.
        let mut current: Option<(wl_surface::WlSurface, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, Side, (u32, u32))> = None;
        let mut old_buffers: Vec<wl_buffer::WlBuffer> = Vec::new();
        while let Ok(g) = rx.recv() {
            if g.3 < 0.0 {
                screen = (g.1, g.2);
                continue;
            }
            if g.3 == 0.0 {
                if let Some((s, l, ..)) = current.take() {
                    l.destroy();
                    s.destroy();
                    let _ = conn.flush();
                }
                continue;
            }
            let ((x, y, w, h), (fx, fy, fw, fh)) = glow_rects(g.0, g.1, g.2, g.3, screen, THICK);
            if current.as_ref().is_none_or(|c| c.2 != g.0 || c.3 != (w, h)) {
                if let Some((s, l, ..)) = current.take() {
                    l.destroy();
                    s.destroy();
                }
                let surface = compositor.create_surface(&qh, ());
                let layer = shell.get_layer_surface(&surface, None, zwlr_layer_shell_v1::Layer::Overlay, "airbridge-edge".into(), &qh, ());
                use zwlr_layer_surface_v1::Anchor;
                let anchor = match g.0 {
                    Side::Left => Anchor::Left | Anchor::Top,
                    Side::Right => Anchor::Right | Anchor::Top,
                    Side::Top => Anchor::Top | Anchor::Left,
                    Side::Bottom => Anchor::Bottom | Anchor::Left,
                };
                layer.set_anchor(anchor);
                layer.set_size(w, h);
                layer.set_margin(if g.0.vertical() { y } else { 0 }, 0, 0, if g.0.vertical() { 0 } else { x });
                layer.set_exclusive_zone(-1);
                layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
                let empty = compositor.create_region(&qh, ());
                surface.set_input_region(Some(&empty));
                empty.destroy();
                state.configured = None;
                surface.commit();
                let _ = queue.roundtrip(&mut state);
                if let Some(serial) = state.configured {
                    layer.ack_configure(serial);
                }
                current = Some((surface, layer, g.0, (w, h)));
            }
            let Some((surface, ..)) = current.as_ref() else { continue };
            if let Some(buffer) = paint(&shm, &qh, w, h, (fx, fy, fw, fh)) {
                surface.attach(Some(&buffer), 0, 0);
                surface.damage_buffer(0, 0, w as i32, h as i32);
                surface.commit();
                old_buffers.push(buffer);
                // The compositor may still read the last one; older ones are done with.
                while old_buffers.len() > 2 {
                    old_buffers.remove(0).destroy();
                }
            }
            let _ = queue.dispatch_pending(&mut state);
            let _ = conn.flush();
        }
        None
    }

    /// A shared-memory buffer with the dim bar and its bright fill.
    fn paint(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, w: u32, h: u32, (fx, fy, fw, fh): (i32, i32, u32, u32)) -> Option<wl_buffer::WlBuffer> {
        let size = (w * h * 4) as usize;
        let mut px = Vec::with_capacity(size);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let inside = x >= fx && x < fx + fw as i32 && y >= fy && y < fy + fh as i32;
                px.extend_from_slice(&(if inside { BRIGHT } else { DIM }).to_le_bytes());
            }
        }
        let fd = rustix::fs::memfd_create("airbridge-glow", rustix::fs::MemfdFlags::CLOEXEC).ok()?;
        let mut file = std::fs::File::from(fd);
        file.write_all(&px).ok()?;
        use std::os::fd::AsFd;
        let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        Some(buffer)
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for State {
        fn event(state: &mut Self, _: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, e: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = e {
                state.configured = Some(serial);
            }
        }
    }
    macro_rules! ignore {
        ($($t:ty),*) => {$(
            impl Dispatch<$t, ()> for State {
                fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
            }
        )*};
    }
    ignore!(wl_compositor::WlCompositor, wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_buffer::WlBuffer, wl_surface::WlSurface, wl_region::WlRegion, zwlr_layer_shell_v1::ZwlrLayerShellV1);
}
