//! Bringing this app's own window back to the front on X11: the window manager is asked to activate it
//! (`_NET_ACTIVE_WINDOW`, honoured by every EWMH desktop), which also un-minimises it. Toolkits can't un-minimise a
//! window themselves on X11.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

/// This process's top-level window titled `title`, on an X11 connection.
fn own_window(conn: &impl Connection, root: u32, title: &str) -> Option<u32> {
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (list, pid_atom, name_atom, utf8) = (atom("_NET_CLIENT_LIST")?, atom("_NET_WM_PID")?, atom("_NET_WM_NAME")?, atom("UTF8_STRING")?);
    let windows = conn.get_property(false, root, list, AtomEnum::WINDOW, 0, 1024).ok()?.reply().ok()?.value32()?.collect::<Vec<u32>>();
    let me = std::process::id();
    windows.into_iter().find(|&w| {
        let pid = conn.get_property(false, w, pid_atom, AtomEnum::CARDINAL, 0, 1).ok().and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()));
        let name = conn.get_property(false, w, name_atom, utf8, 0, 256).ok().and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned());
        pid == Some(me) && name.as_deref() == Some(title)
    })
}

/// Activates the window of this process titled `title`. False when there is no X11 display or no such window.
pub fn activate_own(title: &str) -> bool {
    let Ok((conn, screen)) = x11rb::connect(None) else { return false };
    let root = conn.setup().roots[screen].root;
    let Some(active) = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok().and_then(|c| c.reply().ok()).map(|r| r.atom) else { return false };
    let Some(w) = own_window(&conn, root, title) else { return false };
    let _ = conn.map_window(w);
    // Source 2 ("pager"): a request the user made, so the window manager doesn't just flash it.
    let ev = ClientMessageEvent::new(32, w, active, [2u32, 0, 0, 0, 0]);
    let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
    conn.flush().is_ok()
}

/// The whole keyboard for one of this process's windows (a full-screen view of another computer): the window manager's
/// shortcuts (Alt+Tab, Super) stop working here while it lasts, and every key comes to `on_key` as a Linux key code
/// (evdev), from the physical key (any layout). Ends when dropped. X11 only (Wayland compositors don't allow it).
pub struct KeyboardGrab {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl KeyboardGrab {
    pub fn start(title: &str, mut on_key: impl FnMut(u16, bool) + Send + 'static) -> Option<KeyboardGrab> {
        use x11rb::protocol::xproto::{GrabMode, GrabStatus};
        use x11rb::protocol::Event;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let w = own_window(&conn, root, title)?;
        let r = conn.grab_keyboard(false, w, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC).ok()?.reply().ok()?;
        if r.status != GrabStatus::SUCCESS {
            return None;
        }
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("keyboard-grab".into())
            .spawn(move || {
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    match conn.poll_for_event() {
                        // X key codes are Linux key codes + 8.
                        Ok(Some(Event::KeyPress(e))) => on_key((e.detail as u16).saturating_sub(8), true),
                        Ok(Some(Event::KeyRelease(e))) => on_key((e.detail as u16).saturating_sub(8), false),
                        Ok(Some(_)) => {}
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(4)),
                        Err(_) => break,
                    }
                }
                let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                let _ = conn.flush();
            })
            .ok()?;
        Some(KeyboardGrab { stop })
    }
}

impl Drop for KeyboardGrab {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
