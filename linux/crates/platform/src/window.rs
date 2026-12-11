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

/// Keeps this process's window titled `title` out of the taskbar and the window switcher (the tray panel, like a menu
/// bar app's). X11 (EWMH `_NET_WM_STATE_SKIP_TASKBAR`/`SKIP_PAGER`); false elsewhere.
pub fn skip_taskbar(title: &str) -> bool {
    let Ok((conn, screen)) = x11rb::connect(None) else { return false };
    let root = conn.setup().roots[screen].root;
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (Some(state), Some(taskbar), Some(pager), Some(above)) =
        (atom("_NET_WM_STATE"), atom("_NET_WM_STATE_SKIP_TASKBAR"), atom("_NET_WM_STATE_SKIP_PAGER"), atom("_NET_WM_STATE_ABOVE"))
    else {
        return false;
    };
    let Some(w) = own_window(&conn, root, title) else { return false };
    for (a, b) in [(taskbar, pager), (above, 0)] {
        // 1 = add, source 1 = application.
        let ev = ClientMessageEvent::new(32, w, state, [1u32, a, b, 1, 0]);
        let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
    }
    conn.flush().is_ok()
}

/// Keeps this process's window titled `title` on the desktop like a widget: under other windows, on every workspace,
/// out of the taskbar and the window switcher. X11 (EWMH; XWayland windows too on GNOME and KDE).
pub fn keep_on_desktop(title: &str) -> bool {
    let Ok((conn, screen)) = x11rb::connect(None) else { return false };
    let root = conn.setup().roots[screen].root;
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (Some(state), Some(taskbar), Some(pager), Some(below), Some(sticky), Some(desktop)) =
        (atom("_NET_WM_STATE"), atom("_NET_WM_STATE_SKIP_TASKBAR"), atom("_NET_WM_STATE_SKIP_PAGER"), atom("_NET_WM_STATE_BELOW"), atom("_NET_WM_STATE_STICKY"), atom("_NET_WM_DESKTOP"))
    else {
        return false;
    };
    let Some(w) = own_window(&conn, root, title) else { return false };
    for (a, b) in [(taskbar, pager), (below, sticky)] {
        let ev = ClientMessageEvent::new(32, w, state, [1u32, a, b, 1, 0]);
        let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
    }
    // All workspaces.
    let ev = ClientMessageEvent::new(32, w, desktop, [0xFFFF_FFFFu32, 1, 0, 0, 0]);
    let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
    conn.flush().is_ok()
}

/// A drag starting anywhere on the desktop (X11: the XDND selection gets a new owner, which every file manager sets as
/// a drag begins) and ending (no button held any more). For the drop dock: AirBridge comes forward to be dropped on.
pub fn watch_drags(on: impl Fn(bool) + Send + 'static) -> bool {
    use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
    use x11rb::protocol::Event;
    let Ok((conn, n)) = x11rb::connect(None) else { return false };
    let root = conn.setup().roots[n].root;
    let Some(sel) = conn.intern_atom(false, b"XdndSelection").ok().and_then(|c| c.reply().ok()).map(|r| r.atom) else { return false };
    if conn.xfixes_query_version(5, 0).ok().and_then(|c| c.reply().ok()).is_none() {
        return false;
    }
    if conn.xfixes_select_selection_input(root, sel, SelectionEventMask::SET_SELECTION_OWNER).ok().and_then(|c| c.check().ok()).is_none() {
        return false;
    }
    std::thread::Builder::new()
        .name("drag-watch".into())
        .spawn(move || loop {
            let Ok(ev) = conn.wait_for_event() else { return };
            let Event::XfixesSelectionNotify(e) = ev else { continue };
            if e.owner == 0 {
                continue;
            }
            on(true);
            // Until the button is let go.
            std::thread::sleep(std::time::Duration::from_millis(150));
            loop {
                let held = conn.query_pointer(root).ok().and_then(|c| c.reply().ok()).is_some_and(|q| {
                    use x11rb::protocol::xproto::KeyButMask;
                    q.mask.intersects(KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3)
                });
                if !held {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            on(false);
        })
        .is_ok()
}

/// Wayland desktops that tell apps nothing about drags (KDE, Sway, Hyprland…): a 1-pixel, invisible window down the
/// middle third of the screen's right edge, drawn through XWayland. A drag pushed against that edge passes over it; the
/// compositor then hands the drag to XWayland, which tells the window (XdndEnter), and the drop dock comes out. It
/// refuses the drop itself; `on(false)` follows 8 s after the drag left it. Clicks on that one pixel column land on it.
pub fn watch_drag_edge(on: impl Fn(bool) + Send + 'static) -> bool {
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ColormapAlloc, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, VisualClass, WindowClass,
    };
    use x11rb::protocol::Event;
    use x11rb::wrapper::ConnectionExt as _;
    let Ok((conn, n)) = x11rb::connect(None) else { return false };
    let screen = conn.setup().roots[n].clone();
    let atom = |name: &[u8]| conn.intern_atom(false, name).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (Some(aware), Some(enter), Some(position), Some(status), Some(leave), Some(drop), Some(finished)) = (
        atom(b"XdndAware"), atom(b"XdndEnter"), atom(b"XdndPosition"), atom(b"XdndStatus"), atom(b"XdndLeave"), atom(b"XdndDrop"), atom(b"XdndFinished"),
    ) else {
        return false;
    };
    // A 32-bit visual, so the pixel is fully transparent where a compositor runs (XWayland always has one).
    let argb = screen.allowed_depths.iter().filter(|d| d.depth == 32).flat_map(|d| d.visuals.iter())
        .find(|v| v.class == VisualClass::TRUE_COLOR).map(|v| v.visual_id);
    let Ok(win) = conn.generate_id() else { return false };
    let (sw, sh) = (screen.width_in_pixels as i16, screen.height_in_pixels as i16);
    let (y, h) = (sh / 3, (sh / 3).max(1) as u16);
    let mut aux = CreateWindowAux::new().override_redirect(1).border_pixel(0).background_pixel(0).event_mask(EventMask::STRUCTURE_NOTIFY);
    let (depth, visual) = match argb {
        Some(v) => {
            let Ok(cmap) = conn.generate_id() else { return false };
            if conn.create_colormap(ColormapAlloc::NONE, cmap, screen.root, v).is_err() {
                return false;
            }
            aux = aux.colormap(cmap);
            (32, v)
        }
        None => (screen.root_depth, screen.root_visual),
    };
    if conn.create_window(depth, win, screen.root, sw - 1, y, 1, h, 0, WindowClass::INPUT_OUTPUT, visual, &aux).is_err() {
        return false;
    }
    let _ = conn.change_property32(PropMode::REPLACE, win, aware, AtomEnum::ATOM, &[5]);
    let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"AirBridge drop edge");
    let _ = conn.map_window(win);
    if conn.flush().is_err() {
        return false;
    }
    std::thread::Builder::new()
        .name("drag-edge".into())
        .spawn(move || {
            let mut left_at: Option<std::time::Instant> = None;
            let mut active = false;
            let mut raised = std::time::Instant::now();
            loop {
                // Wake now and then to raise the strip again and to end a drag that left.
                let ev = match conn.poll_for_event() {
                    Ok(Some(ev)) => ev,
                    Ok(None) => {
                        if active && left_at.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(8)) {
                            active = false;
                            left_at = None;
                            on(false);
                        }
                        if raised.elapsed() > std::time::Duration::from_secs(2) {
                            raised = std::time::Instant::now();
                            let _ = conn.configure_window(win, &x11rb::protocol::xproto::ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE));
                            let _ = conn.flush();
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        continue;
                    }
                    Err(_) => return,
                };
                let Event::ClientMessage(m) = ev else { continue };
                let d = m.data.as_data32();
                let source = d[0];
                let reply = |kind: u32, data: [u32; 5]| {
                    let ev = ClientMessageEvent::new(32, source, kind, data);
                    let _ = conn.send_event(false, source, EventMask::NO_EVENT, ev);
                    let _ = conn.flush();
                };
                if std::env::var_os("AIRBRIDGE_DRAG_EDGE").is_some() {
                    eprintln!("drag edge: message {} from {source:#x}", m.type_);
                }
                if m.type_ == enter {
                    left_at = None;
                    if !active {
                        active = true;
                        on(true);
                    }
                } else if m.type_ == position {
                    reply(status, [win, 0, 0, 0, 0]); // seen, not taken: the drop goes to the panel
                } else if m.type_ == leave {
                    left_at = Some(std::time::Instant::now());
                } else if m.type_ == drop {
                    reply(finished, [win, 0, 0, 0, 0]);
                    left_at = Some(std::time::Instant::now());
                }
            }
        })
        .is_ok()
}

/// Where the pointer is, asked often (an open X11 connection). X11 only.
pub struct PointerProbe {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
}

impl PointerProbe {
    pub fn open() -> Option<PointerProbe> {
        let (conn, n) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[n].root;
        Some(PointerProbe { conn, root })
    }
    pub fn pos(&self) -> Option<(i32, i32)> {
        let r = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((r.root_x as i32, r.root_y as i32))
    }
}

/// The X11 screen size in pixels (None on Wayland, where apps can't place windows).
pub fn screen_size() -> Option<(i32, i32)> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let r = &conn.setup().roots[screen];
    Some((r.width_in_pixels as i32, r.height_in_pixels as i32))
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
