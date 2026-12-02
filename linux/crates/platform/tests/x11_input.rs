//! XTest injection against a real X server. Runs only where `DISPLAY` is set (a desktop, or Xvfb in CI); skipped
//! elsewhere.

#![cfg(target_os = "linux")]

use platform::input::X11;

#[test]
fn moves_and_warps_the_pointer() {
    if std::env::var_os("DISPLAY").is_none() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        eprintln!("no X11 display: skipped");
        return;
    }
    let mut x = X11::open().expect("XTest");
    assert!(x.size.0 > 0.0 && x.size.1 > 0.0);
    x.warp(100.0, 100.0);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(x.pointer(), Some((100, 100)));
    x.move_rel(25.5, -10.0);
    x.move_rel(0.5, 0.0); // the half pixels add up
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(x.pointer(), Some((126, 90)));
    x.warp(10_000.0, 5.0);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(x.pointer().map(|p| p.1), Some(5), "past the edge stays on screen");
}
