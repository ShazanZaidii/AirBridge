//! H.264 encoding for screen sharing: real-time screen-content mode, no B-frames, every core, parameter sets with
//! every keyframe (§8.7).

use crate::scale::I420;
use openh264::encoder::{BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, UsageType};
use openh264::OpenH264API;

pub struct H264 {
    enc: Encoder,
    pub w: usize,
    pub h: usize,
}

impl H264 {
    pub fn new(w: usize, h: usize, fps: u32, bitrate: u32) -> Result<H264, String> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4) as u16;
        let cfg = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .complexity(Complexity::Low)
            .num_threads(threads)
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .skip_frames(true);
        let enc = Encoder::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| e.to_string())?;
        Ok(H264 { enc, w, h })
    }

    /// One picture. Returns the Annex-B access unit and whether it is a keyframe; an empty unit means the encoder
    /// skipped the frame (rate control).
    pub fn encode(&mut self, pic: &I420, key: bool) -> Result<(Vec<u8>, bool), String> {
        if key {
            self.enc.force_intra_frame();
        }
        let bs = self.enc.encode(pic).map_err(|e| e.to_string())?;
        let is_key = matches!(bs.frame_type(), FrameType::IDR | FrameType::I);
        Ok((bs.to_vec(), is_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::bgrx_to_i420;

    #[test]
    fn encodes_a_keyframe_with_parameter_sets() {
        let (w, h) = (320, 192);
        let mut e = H264::new(w, h, 60, 2_000_000).unwrap();
        let src: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
        let pic = bgrx_to_i420(&src, w, h, w * 4, w, h);
        let (au, key) = e.encode(&pic, true).unwrap();
        assert!(key);
        assert_eq!(&au[..4], &[0, 0, 0, 1], "Annex-B start code");
        let nal_types: Vec<u8> = au.windows(5).filter(|w| w[..4] == [0, 0, 0, 1]).map(|w| w[4] & 0x1F).collect();
        assert!(nal_types.contains(&7) && nal_types.contains(&8) && nal_types.contains(&5), "SPS, PPS, IDR: {nal_types:?}");
        let (au2, key2) = e.encode(&pic, false).unwrap();
        assert!(!key2, "the next frame is not a keyframe");
        assert!(au2.len() < au.len());
    }
}
