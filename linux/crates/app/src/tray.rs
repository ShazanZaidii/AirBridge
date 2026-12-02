//! The tray icon (StatusNotifierItem over D-Bus): shown by KDE, Xfce, Cinnamon, MATE and Ubuntu's GNOME (stock GNOME with
//! the AppIndicator extension). AirBridge keeps running behind it with its window closed, so devices stay connected.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;

use slint::ComponentHandle;

use crate::ui::MainWindow;

struct AirTray {
    window: slint::Weak<MainWindow>,
}

pub fn show(window: &slint::Weak<MainWindow>) {
    let _ = window.upgrade_in_event_loop(|w| {
        let _ = w.show();
        w.window().set_minimized(false);
        // On X11 only the window manager can un-minimise it or bring it in front.
        platform::window::activate_own("AirBridge");
    });
}

impl ksni::Tray for AirTray {
    fn id(&self) -> String {
        "airbridge".into()
    }
    fn title(&self) -> String {
        "AirBridge".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22, 32, 48].into_iter().map(icon).collect()
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        show(&self.window);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            StandardItem { label: "Open AirBridge".into(), activate: Box::new(|t: &mut Self| show(&t.window)), ..Default::default() }.into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit AirBridge".into(),
                activate: Box::new(|_: &mut Self| {
                    let _ = slint::quit_event_loop();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Puts AirBridge in the tray, now or as soon as the desktop's tray appears (at login AirBridge can start before the
/// panel). The flag says whether it is there (the window then hides on close instead of minimising).
pub fn start(window: slint::Weak<MainWindow>) -> Arc<AtomicBool> {
    let shown = Arc::new(AtomicBool::new(false));
    let flag = shown.clone();
    let _ = std::thread::Builder::new().name("tray".into()).spawn(move || {
        // Every 3 s for 2 minutes, then give up quietly (a desktop without a tray: GNOME without AppIndicator).
        for attempt in 0..40 {
            match (AirTray { window: window.clone() }).spawn() {
                Ok(handle) => {
                    flag.store(true, Ordering::Relaxed);
                    std::mem::forget(handle); // lives as long as the app
                    return;
                }
                Err(e) if attempt == 0 => eprintln!("airbridge: no tray yet ({e}); trying again for a while"),
                Err(_) => {}
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    });
    shown
}

/// The tray icon: AirBridge's app icon (a white bridge on a charcoal rounded square), `size` px, ARGB32 (network byte
/// order). A filled tile reads on light and dark panels alike.
fn icon(size: i32) -> ksni::Icon {
    let s = size as f32;
    let soft = |d: f32| (d + 0.5).clamp(0.0, 1.0); // one-pixel soft edge, d = distance inside
    let inset = s * 0.04;
    let radius = s * 0.24;
    let (cx, cy) = (s / 2.0, s * 0.66);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Rounded square.
            let qx = (px - s / 2.0).abs() - (s / 2.0 - inset - radius);
            let qy = (py - s / 2.0).abs() - (s / 2.0 - inset - radius);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
            let tile = soft(-outside);
            // Arch and deck.
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let arch = if py <= cy { soft(d - s * 0.17).min(soft(s * 0.29 - d)) } else { 0.0 };
            let deck = soft(py - cy).min(soft(cy + s * 0.08 - py)).min(soft(px - s * 0.18)).min(soft(s * 0.82 - px));
            let mark = arch.max(deck) * tile;
            let v = 0x1c as f32 + (255.0 - 0x1c as f32) * if tile > 0.0 { mark / tile } else { 0.0 };
            data.extend_from_slice(&[(tile * 255.0) as u8, v as u8, v as u8, v as u8]);
        }
    }
    ksni::Icon { width: size, height: size, data }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_square_argb() {
        let i = super::icon(22);
        assert_eq!(i.data.len(), 22 * 22 * 4);
        assert!(i.data.chunks(4).any(|p| p[0] == 255), "has solid pixels");
        assert!(i.data.chunks(4).any(|p| p[0] == 0), "and clear corners");
        assert!(i.data.chunks(4).any(|p| p[1] == 255) && i.data.chunks(4).any(|p| p[0] == 255 && p[1] == 0x1c), "white mark on charcoal");
    }
}
