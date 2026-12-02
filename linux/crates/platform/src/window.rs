//! Bringing this app's own window back to the front on X11: the window manager is asked to activate it
//! (`_NET_ACTIVE_WINDOW`, honoured by every EWMH desktop), which also un-minimises it. Toolkits can't un-minimise a
//! window themselves on X11.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

/// Activates the window of this process titled `title`. False when there is no X11 display or no such window.
pub fn activate_own(title: &str) -> bool {
    let Ok((conn, screen)) = x11rb::connect(None) else { return false };
    let root = conn.setup().roots[screen].root;
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (Some(list), Some(pid_atom), Some(name_atom), Some(utf8), Some(active)) =
        (atom("_NET_CLIENT_LIST"), atom("_NET_WM_PID"), atom("_NET_WM_NAME"), atom("UTF8_STRING"), atom("_NET_ACTIVE_WINDOW"))
    else {
        return false;
    };
    let Some(windows) = conn
        .get_property(false, root, list, AtomEnum::WINDOW, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect::<Vec<u32>>()))
    else {
        return false;
    };
    let me = std::process::id();
    let found = windows.into_iter().find(|&w| {
        let pid = conn.get_property(false, w, pid_atom, AtomEnum::CARDINAL, 0, 1).ok().and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()));
        let name = conn.get_property(false, w, name_atom, utf8, 0, 256).ok().and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned());
        pid == Some(me) && name.as_deref() == Some(title)
    });
    let Some(w) = found else { return false };
    let _ = conn.map_window(w);
    // Source 2 ("pager"): a request the user made, so the window manager doesn't just flash it.
    let ev = ClientMessageEvent::new(32, w, active, [2u32, 0, 0, 0, 0]);
    let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
    conn.flush().is_ok()
}
