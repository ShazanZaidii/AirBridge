//! H.264 encoding for screen sharing: real-time, no B-frames, parameter sets with every keyframe (§8.7).

use openh264::encoder::{Encoder, EncoderConfig, FrameType};
use openh264::formats::{RgbSliceU8, YUVBuffer};
use openh264::OpenH264API;

pub struct H264 {
    enc: Encoder,
    pub w: usize,
    pub h: usize,
}

impl H264 {
    pub fn new(w: usize, h: usize, fps: u32, bitrate: u32) -> Result<H264, String> {
        let cfg = EncoderConfig::new().bitrate(openh264::encoder::BitRate::from_bps(bitrate)).max_frame_rate(openh264::encoder::FrameRate::from_hz(fps as f32)).skip_frames(false);
        let enc = Encoder::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| e.to_string())?;
        Ok(H264 { enc, w, h })
    }

    /// One RGB picture (`w × h × 3`). Returns the Annex-B access unit and whether it is a keyframe; an empty unit
    /// means the encoder skipped the frame.
    pub fn encode(&mut self, rgb: &[u8], key: bool) -> Result<(Vec<u8>, bool), String> {
        if key {
            self.enc.force_intra_frame();
        }
        let yuv = YUVBuffer::from_rgb_source(RgbSliceU8::new(rgb, (self.w, self.h)));
        let bs = self.enc.encode(&yuv).map_err(|e| e.to_string())?;
        let is_key = matches!(bs.frame_type(), FrameType::IDR | FrameType::I);
        Ok((bs.to_vec(), is_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_a_keyframe_with_parameter_sets() {
        let (w, h) = (320, 192);
        let mut e = H264::new(w, h, 30, 1_000_000).unwrap();
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i % 251) as u8).collect();
        let (au, key) = e.encode(&rgb, true).unwrap();
        assert!(key);
        assert_eq!(&au[..4], &[0, 0, 0, 1], "Annex-B start code");
        let nal_types: Vec<u8> = au.windows(5).filter(|w| w[..4] == [0, 0, 0, 1]).map(|w| w[4] & 0x1F).collect();
        assert!(nal_types.contains(&7) && nal_types.contains(&8) && nal_types.contains(&5), "SPS, PPS, IDR: {nal_types:?}");
        let (au2, key2) = e.encode(&rgb, false).unwrap();
        assert!(!key2, "the next frame is not a keyframe");
        assert!(au2.len() < au.len(), "and much smaller ({} vs {})", au2.len(), au.len());
    }
}
