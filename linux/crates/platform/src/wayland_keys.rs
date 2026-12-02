//! Wayland: a full-screen view of another computer asks the compositor to pass every shortcut to it (Super, Alt+Tab…)
//! with the standard `keyboard-shortcuts-inhibit` protocol, the way VM and remote-desktop apps do. GNOME asks the user
//! once; KDE, Sway, Hyprland and other wlroots desktops allow it. The keys then reach the window as usual. Ends when
//! dropped (or when the compositor or the user withdraws it).

use std::ffi::c_void;

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};

#[derive(Default)]
struct State {
    active: Option<bool>,
}

pub struct ShortcutsInhibit {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    inhibitor: ZwpKeyboardShortcutsInhibitorV1,
}

impl ShortcutsInhibit {
    /// For the window whose Wayland display and surface are given (from the toolkit's native handle).
    ///
    /// # Safety
    /// `display` and `surface` must be the live `wl_display*` and `wl_surface*` of a window that outlives this.
    pub unsafe fn start(display: *mut c_void, surface: *mut c_void) -> Result<ShortcutsInhibit, String> {
        let backend = Backend::from_foreign_display(display.cast());
        let conn = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let manager: ZwpKeyboardShortcutsInhibitManagerV1 =
            globals.bind(&qh, 1..=1, ()).map_err(|_| "this desktop doesn't offer keyboard-shortcuts-inhibit".to_string())?;
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).map_err(|e| e.to_string())?;
        let id = ObjectId::from_ptr(WlSurface::interface(), surface.cast()).map_err(|e| e.to_string())?;
        let surface = WlSurface::from_id(&conn, id).map_err(|e| e.to_string())?;
        let inhibitor = manager.inhibit_shortcuts(&surface, &seat, &qh, ());
        let mut state = State::default();
        let _ = queue.roundtrip(&mut state);
        Ok(ShortcutsInhibit { conn, queue, state, inhibitor })
    }

    /// The compositor passes the shortcuts now (GNOME: after the user allowed it). None: no answer yet.
    pub fn active(&mut self) -> Option<bool> {
        let _ = self.queue.dispatch_pending(&mut self.state);
        self.state.active
    }
}

impl Drop for ShortcutsInhibit {
    fn drop(&mut self) {
        self.inhibitor.destroy();
        let _ = self.conn.flush();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpKeyboardShortcutsInhibitManagerV1, ()> for State {
    fn event(_: &mut Self, _: &ZwpKeyboardShortcutsInhibitManagerV1, _: <ZwpKeyboardShortcutsInhibitManagerV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for State {
    fn event(state: &mut Self, _: &ZwpKeyboardShortcutsInhibitorV1, e: zwp_keyboard_shortcuts_inhibitor_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => state.active = Some(true),
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => state.active = Some(false),
            _ => {}
        }
    }
}
