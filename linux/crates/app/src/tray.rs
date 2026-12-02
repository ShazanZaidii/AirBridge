//! The tray icon (StatusNotifierItem over D-Bus): shown by KDE, Xfce, Cinnamon, MATE and Ubuntu's GNOME (stock GNOME with
//! the AppIndicator extension). AirBridge keeps running behind it with its window closed, so devices stay connected.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;

use crate::ui::MainWindow;

struct AirTray {
    window: slint::Weak<MainWindow>,
}

/// Opens AirBridge (the tray's menu, a second start): the panel, or the window without a tray.
pub fn show(window: &slint::Weak<MainWindow>) {
    let _ = window.upgrade_in_event_loop(|w| crate::ui::panel_show(&w, 0, 0));
}

impl ksni::Tray for AirTray {
    fn id(&self) -> String {
        "airbridge".into()
    }
    fn title(&self) -> String {
        "AirBridge".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [32, 64, 256].into_iter().map(icon).collect()
    }
    // A click on the icon opens (or closes) the panel under it, like a menu bar app.
    fn activate(&mut self, x: i32, y: i32) {
        let _ = slint::invoke_from_event_loop(move || crate::ui::panel_toggle(x, y));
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
                    let _ = slint::invoke_from_event_loop(crate::ui::panel_mode);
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

/// The tray icon: AirBridge's own app icon (the one on every other system), from its PNGs, ARGB32 (network byte order).
fn icon(size: i32) -> ksni::Icon {
    let png: &[u8] = match size {
        ..=32 => include_bytes!("../assets/icon-32.png"),
        33..=64 => include_bytes!("../assets/icon-64.png"),
        _ => include_bytes!("../assets/icon-256.png"),
    };
    let (w, h, rgba) = decode(png).unwrap_or((0, 0, Vec::new()));
    let data = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    ksni::Icon { width: w as i32, height: h as i32, data }
}

/// A PNG as RGBA8.
fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba).then_some((info.width, info.height, buf))
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_the_app_icon() {
        for size in [32, 64, 256] {
            let i = super::icon(size);
            assert_eq!((i.width, i.height), (size, size));
            assert_eq!(i.data.len(), (size * size * 4) as usize);
        }
    }
}
