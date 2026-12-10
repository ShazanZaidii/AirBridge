//! The edge glow appears on a real desktop (X11, or a Wayland desktop with layer-shell). Skipped without a display.
use platform::edges::Side;
use platform::glow::Glow;

#[test]
fn glow_shows_and_hides() {
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("no display: skipped");
        return;
    }
    let Some(g) = Glow::start((1280.0, 720.0)) else {
        eprintln!("no overlay on this desktop (GNOME Wayland): skipped");
        return;
    };
    for i in 1..=10 {
        g.show(Side::Right, 180.0, 540.0, i as f64 / 10.0);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    std::thread::sleep(std::time::Duration::from_millis(std::env::var("GLOW_HOLD_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
    g.show(Side::Right, 0.0, 0.0, 0.0);
    std::thread::sleep(std::time::Duration::from_millis(100));
}
