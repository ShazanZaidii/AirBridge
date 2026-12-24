//! How sharp and how smooth a shown screen is (§8.7 `mirror_start`), chosen in the viewer window, the same choice for
//! every window. Auto: as sharp as the window shows it, as smooth as this computer's display (up to 120 a second). A
//! lower choice helps a slow Wi-Fi. The same rules as the Mac's and Windows' MirrorQuality.

pub const RESOLUTIONS: [&str; 4] = ["auto", "1080p", "720p", "480p"];
/// The standard rates to choose from; 0 is Auto.
pub const RATES: [u32; 4] = [0, 120, 60, 30];

/// A stored resolution, or "auto" when it is none of the choices.
pub fn resolution(r: &str) -> &'static str {
    RESOLUTIONS.iter().find(|x| **x == r).copied().unwrap_or("auto")
}

/// A stored rate, or 0 (Auto) when it is none of the choices.
pub fn rate(r: u32) -> u32 {
    if RATES.contains(&r) { r } else { 0 }
}

/// The long and short side a resolution may have at most; `None` for Auto.
pub fn bounds(r: &str) -> Option<(u32, u32)> {
    match r {
        "1080p" => Some((1920, 1080)),
        "720p" => Some((1280, 720)),
        "480p" => Some((854, 480)),
        _ => None,
    }
}

/// `w×h` (the window's pixels) made no larger than the resolution, keeping its shape.
pub fn fit(w: u32, h: u32, r: &str) -> (u32, u32) {
    let Some((long, short)) = bounds(r) else { return (w, h) };
    if w == 0 || h == 0 {
        return (w, h);
    }
    let k = (long as f64 / w.max(h) as f64).min(short as f64 / w.min(h) as f64).min(1.0);
    (((w as f64 * k) as u32) & !1, ((h as f64 * k) as u32) & !1)
}

/// Pictures a second to ask for: the chosen rate, or Auto's, the display's own (60, or 120 on a faster one).
pub fn fps(chosen: u32, display_hz: u32) -> u32 {
    if chosen > 0 { chosen } else { (if display_hz > 1 { display_hz } else { 60 }).clamp(30, 120) }
}

/// The bitrate to allow: 30 Mbit/s for a 1080p-sized picture at 60 a second, more for smoother, less for smaller.
pub fn bitrate(w: u32, h: u32, fps: u32) -> u32 {
    let pixels = (w as f64 * h as f64 / (1920.0 * 1080.0)).min(1.0);
    (30_000_000.0 * pixels * fps as f64 / 60.0).clamp(4_000_000.0, 60_000_000.0) as u32
}

/// The longest side Pro mirroring may send (scrcpy `max_size`).
pub fn pro_max_size(r: &str) -> u32 {
    bounds(r).map_or(1920, |b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices() {
        assert_eq!(fit(3024, 1964, "auto"), (3024, 1964), "Auto asks for the window's own pixels");
        let (w, h) = fit(3024, 1964, "1080p");
        assert!(w <= 1920 && h <= 1080 && ((w as f64 / h as f64) - 3024.0 / 1964.0).abs() < 0.01, "1080p fits, same shape");
        let (w, h) = fit(900, 1950, "720p");
        assert!(h <= 1280 && w <= 720, "a phone standing up fits on its long side");
        assert_eq!(fit(800, 600, "1080p"), (800, 600), "never larger than the window");
        assert_eq!((fps(0, 144), fps(0, 60), fps(0, 0), fps(30, 144)), (120, 60, 60, 30), "Auto is the display's rate, up to 120");
        assert_eq!((bitrate(1920, 1080, 60), bitrate(1920, 1080, 120), bitrate(854, 480, 30)), (30_000_000, 60_000_000, 4_000_000));
        assert_eq!((resolution("8k"), rate(75)), ("auto", 0), "unknown stored values mean Auto");
        assert_eq!((pro_max_size("auto"), pro_max_size("720p")), (1920, 1280));
    }
}
