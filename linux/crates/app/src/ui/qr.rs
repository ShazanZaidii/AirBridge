//! The pairing link as a QR code image for the window.

use qrcode::{Color, EcLevel, QrCode};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Black modules on white, a 2-module quiet zone, 4 pixels a module (the window scales it without smoothing).
pub fn image(text: &str) -> Option<Image> {
    if text.is_empty() {
        return None;
    }
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).ok()?;
    let n = code.width();
    let (quiet, scale) = (2usize, 4usize);
    let side = (n + 2 * quiet) * scale;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(side as u32, side as u32);
    let px = buf.make_mut_slice();
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = ((i % side) / scale, (i / side) / scale);
        let dark = x >= quiet && y >= quiet && x < n + quiet && y < n + quiet && code[(x - quiet, y - quiet)] == Color::Dark;
        let v = if dark { 0 } else { 255 };
        *p = Rgba8Pixel { r: v, g: v, b: v, a: 255 };
    }
    Some(Image::from_rgba8(buf))
}

#[cfg(test)]
mod tests {
    #[test]
    fn makes_an_image() {
        let img = super::image("airbridge://pair?v=2&id=x&k=AAAA").unwrap();
        assert!(img.size().width > 80);
        assert!(super::image("").is_none());
    }
}
