//! What's being used on this computer, for its screen time (§15): the app in front and how long since the last key or
//! mouse movement. X11 (EWMH `_NET_ACTIVE_WINDOW`, `WM_CLASS`, the MIT-SCREEN-SAVER idle time). Wayland desktops don't
//! tell apps which window is in front, so there this computer reports no screen time of its own.

use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

pub struct Activity {
    conn: RustConnection,
    root: u32,
    active: u32,
}

impl Activity {
    pub fn open() -> Option<Activity> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return None;
        }
        let (conn, n) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[n].root;
        let active = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok()?.reply().ok()?.atom;
        Some(Activity { conn, root, active })
    }

    /// Seconds since the last key press or mouse movement.
    pub fn idle_secs(&self) -> Option<u64> {
        Some(self.conn.screensaver_query_info(self.root).ok()?.reply().ok()?.ms_since_user_input as u64 / 1000)
    }

    /// The app in front: an id (its window class, lower case) and a name to show.
    pub fn front(&self) -> Option<(String, String)> {
        let w = self.conn.get_property(false, self.root, self.active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?.value32()?.next()?;
        if w == 0 {
            return None;
        }
        let class = self.conn.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?.value;
        app_of(&class)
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
