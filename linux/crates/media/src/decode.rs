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
        let (ys, us, vs) = yuv.strides();
        let mut rgba = vec![0u8; w * h * 4];
        i420_to_rgba(yuv.y(), yuv.u(), yuv.v(), (ys, us, vs), w, h, &mut rgba);
        Ok(Some(Picture { w: w as u32, h: h as u32, rgba }))
    }
}

/// I420 → RGBA for video as phones and Macs encode it: limited range (16–235), BT.709 for HD, BT.601 below 720 lines.
/// Treating it as full range (what the decoder's own conversion does) greys the blacks and dims the colours. Integer
/// maths, rows split across the cores, so a phone's 1080×2400 stays at the stream's frame rate.
pub fn i420_to_rgba(y: &[u8], u: &[u8], v: &[u8], strides: (usize, usize, usize), w: usize, h: usize, out: &mut [u8]) {
    let hd = w.min(h) >= 720;
    // (Cr→R, Cb→G, Cr→G, Cb→B), ×256.
    let (rv, gu, gv, bu) = if hd { (459, 55, 136, 541) } else { (409, 100, 208, 516) };
    let (ys, us, vs) = strides;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let band = h.div_ceil(threads).div_ceil(2) * 2; // even rows per band: chroma rows pair up
    std::thread::scope(|scope| {
        for (bi, chunk) in out.chunks_mut(band * w * 4).enumerate() {
            scope.spawn(move || {
                let y0 = bi * band;
                for (ri, row) in chunk.chunks_mut(w * 4).enumerate() {
                    let yy = y0 + ri;
                    let (yrow, urow, vrow) = (&y[yy * ys..], &u[(yy / 2) * us..], &v[(yy / 2) * vs..]);
                    for x in 0..w {
                        let c = 298 * (yrow[x] as i32 - 16);
                        let d = urow[x / 2] as i32 - 128;
                        let e = vrow[x / 2] as i32 - 128;
                        let px = &mut row[x * 4..x * 4 + 4];
                        px[0] = ((c + rv * e + 128) >> 8).clamp(0, 255) as u8;
                        px[1] = ((c - gu * d - gv * e + 128) >> 8).clamp(0, 255) as u8;
                        px[2] = ((c + bu * d + 128) >> 8).clamp(0, 255) as u8;
                        px[3] = 255;
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::H264;
    use crate::scale::bgrx_to_i420;

    #[test]
    fn limited_range_reaches_true_black_and_white() {
        // Y 16 / 235 with neutral chroma are black / white in limited-range video.
        let (w, h) = (2, 2);
        let mut out = vec![0u8; 16];
        i420_to_rgba(&[16, 235, 16, 235], &[128], &[128], (2, 1, 1), w, h, &mut out);
        assert_eq!(&out[0..3], &[0, 0, 0]);
        assert_eq!(&out[4..7], &[255, 255, 255]);
        // Pure red in BT.601 limited range: Y 81, Cb 90, Cr 240.
        i420_to_rgba(&[81; 4], &[90], &[240], (2, 1, 1), w, h, &mut out);
        assert!(out[0] > 240 && out[1] < 15 && out[2] < 15, "red stays red: {:?}", &out[0..3]);
    }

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
