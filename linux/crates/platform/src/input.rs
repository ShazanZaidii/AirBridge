//! Injecting pointer and keyboard input, the standard way for each session type:
//! - Wayland (GNOME, KDE, …): the RemoteDesktop portal (xdg-desktop-portal). The desktop asks the user once; the
//!   permission is remembered with a restore token.
//! - X11: the XTest extension, which every X server has.
//!
//! Codes are Linux evdev codes; positions are pixels on the whole screen.

use std::path::PathBuf;

pub enum Injector {
    X11(Box<X11>),
    Portal(Box<Portal>),
}

impl Injector {
    /// The right injector for this session, or why there is none.
    pub async fn open() -> Result<Injector, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            Portal::open().await.map(|p| Injector::Portal(Box::new(p)))
        } else {
            X11::open().map(|x| Injector::X11(Box::new(x)))
        }
    }

    /// Opens without asking anyone: X11 always; Wayland only with a permission the user already gave (saved token).
    pub async fn open_quiet() -> Result<Injector, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if !token_path().is_file() {
                return Err("not allowed yet (Set up AirBridge › Control)".into());
            }
            return Portal::open().await.map(|p| Injector::Portal(Box::new(p)));
        }
        X11::open().map(|x| Injector::X11(Box::new(x)))
    }

    /// The screen size in pixels, when the session says.
    pub fn screen(&self) -> Option<(f64, f64)> {
        match self {
            Injector::X11(x) => Some(x.size),
            Injector::Portal(_) => None,
        }
    }

    pub async fn move_rel(&mut self, dx: f64, dy: f64) {
        match self {
            Injector::X11(x) => x.move_rel(dx, dy),
            Injector::Portal(p) => p.move_rel(dx, dy).await,
        }
    }
    pub async fn warp(&mut self, x: f64, y: f64) {
        match self {
            Injector::X11(i) => i.warp(x, y),
            Injector::Portal(_) => {} // needs a shared screen stream to place the pointer; relative motion still works
        }
    }
    pub async fn button(&mut self, code: u16, down: bool) {
        match self {
            Injector::X11(x) => x.button(code, down),
            Injector::Portal(p) => p.button(code, down).await,
        }
    }
    /// Content motion (+dy = content up = wheel down). `px` = smooth trackpad pixels, else notches.
    pub async fn scroll(&mut self, dx: f64, dy: f64, px: bool) {
        match self {
            Injector::X11(x) => x.scroll(dx, dy, px),
            Injector::Portal(p) => p.scroll(dx, dy, px).await,
        }
    }
    pub async fn key(&mut self, code: u16, down: bool) {
        match self {
            Injector::X11(x) => x.key(code, down),
            Injector::Portal(p) => p.key(code, down).await,
        }
    }
}

/// A Wayland session, where the RemoteDesktop portal can be asked for control.
pub fn portal_possible() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// The user already allowed control on Wayland (a saved portal token).
pub fn portal_allowed() -> bool {
    token_path().is_file()
}

// ------------------------------------------------------------------------------------------------ X11 (XTest)

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;
/// Trackpad pixels per wheel notch (X11 only knows notches).
const PX_PER_NOTCH: f64 = 40.0;

pub struct X11 {
    conn: RustConnection,
    root: u32,
    pub size: (f64, f64),
    /// Sub-pixel motion and sub-notch scrolling carried to the next event.
    rest: (f64, f64),
    scroll_rest: (f64, f64),
}

impl X11 {
    pub fn open() -> Result<X11, String> {
        let (conn, n) = x11rb::connect(None).map_err(|e| format!("no X display: {e}"))?;
        conn.xtest_get_version(2, 2).map_err(|e| e.to_string())?.reply().map_err(|_| "the X server has no XTest".to_string())?;
        let s = &conn.setup().roots[n];
        let (root, size) = (s.root, (s.width_in_pixels as f64, s.height_in_pixels as f64));
        Ok(X11 { conn, root, size, rest: (0.0, 0.0), scroll_rest: (0.0, 0.0) })
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
        let _ = self.conn.xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0);
        let _ = self.conn.flush();
    }

    pub fn move_rel(&mut self, dx: f64, dy: f64) {
        let (fx, fy) = (dx + self.rest.0, dy + self.rest.1);
        let (ix, iy) = (fx.trunc(), fy.trunc());
        self.rest = (fx - ix, fy - iy);
        if ix != 0.0 || iy != 0.0 {
            self.fake(MOTION, 1, ix as i16, iy as i16); // detail 1 = relative
        }
    }

    pub fn warp(&mut self, x: f64, y: f64) {
        self.rest = (0.0, 0.0);
        self.fake(MOTION, 0, x.round() as i16, y.round() as i16);
    }

    /// evdev BTN_LEFT/RIGHT/MIDDLE → X buttons 1/3/2.
    pub fn button(&mut self, code: u16, down: bool) {
        let b = match code {
            0x110 => 1,
            0x111 => 3,
            0x112 => 2,
            _ => return,
        };
        self.fake(if down { BUTTON_PRESS } else { BUTTON_RELEASE }, b, 0, 0);
    }

    pub fn scroll(&mut self, dx: f64, dy: f64, px: bool) {
        let per = if px { PX_PER_NOTCH } else { 1.0 };
        let (fx, fy) = (dx / per + self.scroll_rest.0, dy / per + self.scroll_rest.1);
        let (nx, ny) = (fx.trunc(), fy.trunc());
        self.scroll_rest = (fx - nx, fy - ny);
        // X buttons: 4 up, 5 down, 6 left, 7 right. Content up (+dy) = scrolling down.
        let clicks = |n: f64, pos: u8, neg: u8| (if n > 0.0 { pos } else { neg }, n.abs() as usize);
        for (b, n) in [clicks(ny, 5, 4), clicks(nx, 7, 6)] {
            for _ in 0..n.min(20) {
                self.fake(BUTTON_PRESS, b, 0, 0);
                self.fake(BUTTON_RELEASE, b, 0, 0);
            }
        }
    }

    pub fn key(&mut self, code: u16, down: bool) {
        let kc = code.saturating_add(8); // X key codes are evdev + 8
        if kc <= 255 {
            self.fake(if down { KEY_PRESS } else { KEY_RELEASE }, kc as u8, 0, 0);
        }
    }

    /// Where the pointer is now (for tests and the edge model).
    pub fn pointer(&self) -> Option<(i16, i16)> {
        let r = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((r.root_x, r.root_y))
    }
}

// ------------------------------------------------------------------------------------------------ Wayland (portal)

use ashpd::desktop::remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop};
use ashpd::desktop::{PersistMode, Session};

pub struct Portal {
    proxy: RemoteDesktop<'static>,
    session: Session<'static, RemoteDesktop<'static>>,
}

fn token_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("airbridge/remote-desktop.token")
}

impl Portal {
    /// Starts a remote-desktop session. The first time the desktop asks the user; later the saved token skips that.
    pub async fn open() -> Result<Portal, String> {
        let proxy = RemoteDesktop::new().await.map_err(|e| format!("no RemoteDesktop portal: {e}"))?;
        let session = proxy.create_session().await.map_err(|e| e.to_string())?;
        let token = std::fs::read_to_string(token_path()).ok();
        proxy
            .select_devices(&session, DeviceType::Keyboard | DeviceType::Pointer, token.as_deref(), PersistMode::ExplicitlyRevoked)
            .await
            .map_err(|e| e.to_string())?;
        let started = proxy.start(&session, None).await.map_err(|e| e.to_string())?.response().map_err(|e| format!("not allowed: {e}"))?;
        if let Some(t) = started.restore_token() {
            let _ = std::fs::create_dir_all(token_path().parent().unwrap());
            let _ = std::fs::write(token_path(), t);
        }
        Ok(Portal { proxy, session })
    }

    async fn move_rel(&mut self, dx: f64, dy: f64) {
        let _ = self.proxy.notify_pointer_motion(&self.session, dx, dy).await;
    }
    async fn button(&mut self, code: u16, down: bool) {
        let s = if down { KeyState::Pressed } else { KeyState::Released };
        let _ = self.proxy.notify_pointer_button(&self.session, code as i32, s).await;
    }
    async fn scroll(&mut self, dx: f64, dy: f64, px: bool) {
        if px {
            let _ = self.proxy.notify_pointer_axis(&self.session, dx, dy, true).await;
        } else {
            if dy != 0.0 {
                let _ = self.proxy.notify_pointer_axis_discrete(&self.session, Axis::Vertical, dy.round() as i32).await;
            }
            if dx != 0.0 {
                let _ = self.proxy.notify_pointer_axis_discrete(&self.session, Axis::Horizontal, dx.round() as i32).await;
            }
        }
    }
    async fn key(&mut self, code: u16, down: bool) {
        let s = if down { KeyState::Pressed } else { KeyState::Released };
        let _ = self.proxy.notify_keyboard_keycode(&self.session, code as i32, s).await;
    }
}
