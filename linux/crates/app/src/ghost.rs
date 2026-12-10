//! The ghost of files another computer is dragging across onto this screen (§8.8): shown by the pointer while the drag
//! lasts, gone when it's dropped (the files then arrive as a transfer) or cancelled. X11: Wayland doesn't let an app put
//! a window at the pointer, so there only the "Receiving …" notice shows.

use crate::ui::GhostWindow;
use features::control::Ghost;
use slint::ComponentHandle;
use std::cell::RefCell;

thread_local! {
    static GHOST: RefCell<Option<GhostWindow>> = const { RefCell::new(None) };
}

/// Shows (or updates) the ghost; `None` hides it. Any thread.
pub fn show(g: Option<Ghost>) {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        GHOST.with(|cell| {
            let mut cell = cell.borrow_mut();
            let Some(g) = g else {
                if let Some(w) = cell.as_ref() {
                    let _ = w.hide();
                }
                return;
            };
            if cell.is_none() {
                let Ok(w) = GhostWindow::new() else { return };
                let probe = platform::window::PointerProbe::open();
                let weak = w.as_weak();
                w.on_follow(move || {
                    if let (Some(w), Some((x, y))) = (weak.upgrade(), probe.as_ref().and_then(|p| p.pos())) {
                        w.window().set_position(slint::PhysicalPosition::new(x + 12, y + 14));
                    }
                });
                *cell = Some(w);
            }
            let Some(w) = cell.as_ref() else { return };
            w.set_label(g.label.into());
            w.set_kind(g.kind.into());
            w.set_count(g.count.min(9999) as i32);
            let _ = w.show();
            // Clicks and the drop go to what's under it; not in the taskbar.
            {
                use slint::winit_030::WinitWindowAccessor;
                w.window().with_winit_window(|ww| {
                    let _ = ww.set_cursor_hittest(false);
                });
            }
            platform::window::skip_taskbar("AirBridge drag");
        });
    });
}
