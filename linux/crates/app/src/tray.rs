//! The tray icon (StatusNotifierItem over D-Bus): shown by KDE, Xfce, Cinnamon, MATE and Ubuntu's GNOME (stock GNOME with
//! the AppIndicator extension). AirBridge keeps running behind it with its window closed, so devices stay connected.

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

/// Puts AirBridge in the tray. False when the desktop shows no tray (the window then minimises instead of closing).
pub fn start(window: slint::Weak<MainWindow>) -> bool {
    match (AirTray { window }).spawn() {
        Ok(handle) => {
            std::mem::forget(handle); // lives as long as the app
            true
        }
        Err(e) => {
            eprintln!("airbridge: no tray on this desktop ({e})");
            false
        }
    }
}

/// The tray icon: a charcoal bridge arch over a deck with a thin white edge (it reads on light and dark panels alike),
/// `size` px square, ARGB32 (network byte order).
fn icon(size: i32) -> ksni::Icon {
    let s = size as f32;
    let (cx, cy) = (s / 2.0, s * 0.72);
    // Coverage of the shape grown by `g` px, with a one-pixel soft edge.
    let cover = |px: f32, py: f32, g: f32| -> f32 {
        let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
        let arch = if py <= cy + g { (d - (s * 0.27 - g) + 0.5).clamp(0.0, 1.0).min((s * 0.41 + g - d + 0.5).clamp(0.0, 1.0)) } else { 0.0 };
        let top = s * 0.70 - g;
        let deck = (py - top + 0.5).clamp(0.0, 1.0).min((s * 0.82 + g - py + 0.5).clamp(0.0, 1.0))
            * (px - (s * 0.06 - g)).clamp(0.0, 1.0).min((s * 0.94 + g - px).clamp(0.0, 1.0));
        arch.max(deck)
    };
    let edge = (s / 22.0).max(1.0);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (g, h) = (cover(px, py, 0.0), cover(px, py, edge));
            let a = g.max(h);
            let v = if a > 0.0 { (0x2a as f32 * g + 255.0 * (a - g)) / a } else { 0.0 };
            data.extend_from_slice(&[(a * 255.0) as u8, v as u8, v as u8, v as u8]);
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
        assert!(i.data.chunks(4).any(|p| p[0] == 0), "and clear ones");
    }
}
