//! What's being used on this computer, for its screen time (§15): the app in front and how long since the last key or
//! mouse movement. X11: EWMH `_NET_ACTIVE_WINDOW`, `WM_CLASS`, the MIT-SCREEN-SAVER idle time. Wayland: what the
//! desktop offers ([`crate::wayland_activity`]): the wlr foreign-toplevel protocol or a KWin script for the app in front,
//! ext-idle-notify or GNOME's IdleMonitor for idle time; on GNOME AirBridge's own small Shell extension tells the app in
//! front (until it is loaded, at the next login, the time is counted without the apps).

use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

/// Time counted on a desktop that doesn't say which app is in front.
pub const OTHER: (&str, &str) = ("other", "Other");

pub struct Activity {
    inner: Inner,
}

enum Inner {
    X11 { conn: Box<RustConnection>, root: u32, active: u32 },
    #[cfg(target_os = "linux")]
    Wayland {
        wl: Option<crate::wayland_activity::WaylandActivity>,
        kwin: Option<std::sync::Arc<std::sync::Mutex<String>>>,
        gnome: Option<crate::wayland_activity::gnome::IdleMonitor>,
    },
}

fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

impl Activity {
    /// The sources of this desktop; `idle_secs` is the idle threshold (Wayland reports idle only past one).
    pub fn open(idle_secs: u64) -> Option<Activity> {
        if wayland() {
            #[cfg(target_os = "linux")]
            {
                use crate::wayland_activity::{gnome, kwin, WaylandActivity};
                let wl = WaylandActivity::open(idle_secs);
                let kwin = if wl.as_ref().is_some_and(|w| w.has_front) { None } else { kwin::start() };
                let gnome = if wl.as_ref().is_some_and(|w| w.has_idle) { None } else { gnome::IdleMonitor::open() };
                let idle = wl.as_ref().is_some_and(|w| w.has_idle) || gnome.is_some();
                return idle.then_some(Activity { inner: Inner::Wayland { wl, kwin, gnome } });
            }
            #[cfg(not(target_os = "linux"))]
            return None;
        }
        let (conn, n) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[n].root;
        let active = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok()?.reply().ok()?.atom;
        Some(Activity { inner: Inner::X11 { conn: Box::new(conn), root, active } })
    }

    /// Whether this desktop can tell how long it's used (without starting anything that stays).
    pub fn available() -> bool {
        if wayland() {
            #[cfg(target_os = "linux")]
            return crate::wayland_activity::WaylandActivity::open(120).is_some_and(|w| w.has_idle) || crate::wayland_activity::gnome::IdleMonitor::open().is_some();
            #[cfg(not(target_os = "linux"))]
            return false;
        }
        std::env::var_os("DISPLAY").is_some()
    }

    /// Seconds since the last key press or mouse movement (on Wayland: 0 while in use, the threshold once idle).
    pub fn idle_secs(&self) -> Option<u64> {
        match &self.inner {
            Inner::X11 { conn, root, .. } => Some(conn.screensaver_query_info(*root).ok()?.reply().ok()?.ms_since_user_input as u64 / 1000),
            #[cfg(target_os = "linux")]
            Inner::Wayland { wl, gnome, .. } => wl.as_ref().and_then(|w| w.idle_secs()).or_else(|| gnome.as_ref()?.idle_secs()),
        }
    }

    /// The app in front: an id (its window class or app id, lower case) and a name to show.
    pub fn front(&self) -> Option<(String, String)> {
        match &self.inner {
            Inner::X11 { conn, root, active } => {
                let w = conn.get_property(false, *root, *active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?.value32()?.next()?;
                if w == 0 {
                    return None;
                }
                let class = conn.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?.value;
                app_of(&class)
            }
            #[cfg(target_os = "linux")]
            Inner::Wayland { wl, kwin, .. } => {
                use crate::wayland_activity::app_of_id;
                if let Some(w) = wl.as_ref().filter(|w| w.has_front) {
                    return w.front().and_then(|id| app_of_id(&id));
                }
                if let Some(k) = kwin {
                    let class = k.lock().unwrap().clone();
                    return app_of_id(&class).or_else(|| Some((OTHER.0.into(), OTHER.1.into())));
                }
                Some((OTHER.0.into(), OTHER.1.into()))
            }
        }
    }
}

/// How long since the last key or mouse input here, for where a call rings (§13.5): precise on X11 and GNOME, on other
/// Wayland desktops to the nearest of 10 s and 60 s (what ext-idle-notify tells).
pub enum Idle {
    X11 { conn: Box<RustConnection>, root: u32 },
    #[cfg(target_os = "linux")]
    Wayland(crate::wayland_activity::WaylandActivity),
    #[cfg(target_os = "linux")]
    Gnome(crate::wayland_activity::gnome::IdleMonitor),
}

impl Idle {
    pub fn open() -> Option<Idle> {
        if wayland() {
            #[cfg(target_os = "linux")]
            {
                if let Some(w) = crate::wayland_activity::WaylandActivity::open_with(&[10, 60], false).filter(|w| w.has_idle) {
                    return Some(Idle::Wayland(w));
                }
                return crate::wayland_activity::gnome::IdleMonitor::open().map(Idle::Gnome);
            }
            #[cfg(not(target_os = "linux"))]
            return None;
        }
        let (conn, n) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[n].root;
        Some(Idle::X11 { conn: Box::new(conn), root })
    }

    /// Milliseconds since the last input (blocking; call it off the async runtime).
    pub fn ms(&self) -> Option<u64> {
        match self {
            Idle::X11 { conn, root } => Some(conn.screensaver_query_info(*root).ok()?.reply().ok()?.ms_since_user_input as u64),
            #[cfg(target_os = "linux")]
            Idle::Wayland(w) => w.idle_secs().map(|s| s * 1000),
            #[cfg(target_os = "linux")]
            Idle::Gnome(g) => g.idle_secs().map(|s| s * 1000),
        }
    }
}

/// `WM_CLASS` ("instance\0Class\0") → (id, name): the class, with a readable name ("Xfce4-terminal" → "Xfce4 Terminal").
pub fn app_of(wm_class: &[u8]) -> Option<(String, String)> {
    let parts: Vec<&str> = wm_class.split(|b| *b == 0).filter_map(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty()).collect();
    let class = parts.get(1).or(parts.first())?.trim();
    if class.is_empty() {
        return None;
    }
    let name = class
        .split(['-', '_', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some((class.to_lowercase(), name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_classes_become_apps() {
        assert_eq!(app_of(b"Navigator\0firefox\0"), Some(("firefox".into(), "Firefox".into())));
        assert_eq!(app_of(b"xfce4-terminal\0Xfce4-terminal\0"), Some(("xfce4-terminal".into(), "Xfce4 Terminal".into())));
        assert_eq!(app_of(b"code\0"), Some(("code".into(), "Code".into())));
        assert_eq!(app_of(b""), None);
    }
}
