//! Showing another device's screen: H.264 (Annex-B, as the §8.7 frames carry it) decoded with OpenH264 to RGBA.
//! Low latency: one access unit in, the picture out, nothing buffered.

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

/// A decoded picture: width, height, RGBA8 pixels.
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub struct H264Decoder {
    inner: Decoder,
}

impl H264Decoder {
    pub fn new() -> Result<H264Decoder, String> {
        Ok(H264Decoder { inner: Decoder::new().map_err(|e| e.to_string())? })
    }

    /// One access unit (one frame's NAL units, start-code prefixed) → the picture, when one is complete.
    /// `Err` means the stream is broken until the next keyframe (ask for one).
    pub fn decode(&mut self, au: &[u8]) -> Result<Option<Picture>, String> {
        let Some(yuv) = self.inner.decode(au).map_err(|e| e.to_string())? else { return Ok(None) };
        let (w, h) = yuv.dimensions();
        let mut rgba = vec![0u8; w * h * 4];
        yuv.write_rgba8(&mut rgba);
        Ok(Some(Picture { w: w as u32, h: h as u32, rgba }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::H264;
    use crate::scale::bgrx_to_i420;

    #[test]
    fn decodes_what_the_encoder_makes() {
        let (w, h) = (320, 192);
        let mut e = H264::new(w, h, 60, 4_000_000).unwrap();
        // Left half dark, right half light.
        let src: Vec<u8> = (0..w * h).flat_map(|i| if i % w < w / 2 { [20u8, 20, 20, 255] } else { [230u8, 230, 230, 255] }).collect();
        let pic = bgrx_to_i420(&src, w, h, w * 4, w, h);
        let mut d = H264Decoder::new().unwrap();
        let (au, _) = e.encode(&pic, true).unwrap();
        let out = d.decode(&au).unwrap().expect("a keyframe decodes to a picture");
        assert_eq!((out.w, out.h), (w as u32, h as u32));
        let px = |x: usize, y: usize| out.rgba[(y * w + x) * 4] as i32;
        assert!(px(10, 50) < 60 && px(300, 50) > 190, "the picture survives: {} {}", px(10, 50), px(300, 50));
        let (au2, _) = e.encode(&pic, false).unwrap();
        assert!(d.decode(&au2).unwrap().is_some(), "and the next frame too");
    }
}
