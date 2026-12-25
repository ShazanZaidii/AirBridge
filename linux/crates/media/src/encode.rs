//! H.264 encoding for screen sharing: real-time screen-content mode, no B-frames, multi-slice threading, parameter sets
//! with every keyframe (§8.7).

use crate::scale::I420;
use openh264::encoder::{BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, UsageType};
use openh264::{OpenH264API, Timestamp};
use openh264_sys2::{
    SBitrateInfo, SEncParamExt, DEBLOCKING_IDC_2, ENCODER_OPTION_BITRATE, ENCODER_OPTION_MAX_BITRATE,
    ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, SM_FIXEDSLCNUM_SLICE, SM_SINGLE_SLICE, SPATIAL_LAYER_0, SPATIAL_LAYER_ALL,
};
use std::ffi::c_void;

pub struct H264 {
    enc: Encoder,
    pub w: usize,
    pub h: usize,
    fps: u32,
    bitrate: u32,
    next_pts_ms: u64,
}

impl H264 {
    pub fn new(w: usize, h: usize, fps: u32, bitrate: u32) -> Result<H264, String> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4) as u16;
        let fps = fps.max(1);
        let cfg = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .complexity(Complexity::Low)
            .num_threads(threads)
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .skip_frames(false);
        let mut enc = Encoder::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| e.to_string())?;

        // OpenH264 initializes lazily on the first encode_at call; prime with one blank frame so
        // SEncParamExt overrides stick (and reset cleanly via WelsEncoderParamAdjust) before frame 0.
        let prime = I420::new(w, h);
        enc.encode_at(&prime, Timestamp::ZERO).map_err(|e| e.to_string())?;
        Self::apply_ext_params(&mut enc, threads, bitrate)?;

        Ok(H264 { enc, w, h, fps, bitrate, next_pts_ms: 0 })
    }

    fn apply_ext_params(enc: &mut Encoder, threads: u16, bitrate: u32) -> Result<(), String> {
        let max_bps = bitrate.saturating_mul(3).saturating_div(2).min(i32::MAX as u32) as i32;
        let target_bps = bitrate.min(i32::MAX as u32) as i32;
        unsafe {
            let raw = enc.raw_api();
            let mut params = SEncParamExt::default();
            let rc = raw.get_option(ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, (&mut params as *mut SEncParamExt).cast::<c_void>());
            if rc != 0 {
                return Err(format!("OpenH264 get_option(SVC_ENCODE_PARAM_EXT) failed: {rc}"));
            }
            params.bEnableFrameSkip = false;
            params.iLoopFilterDisableIdc = DEBLOCKING_IDC_2 as i32;
            params.iTargetBitrate = target_bps;
            params.iMaxBitrate = max_bps;
            params.sSpatialLayers[0].iSpatialBitrate = target_bps;
            params.sSpatialLayers[0].iMaxSpatialBitrate = max_bps;
            if threads > 1 {
                params.sSpatialLayers[0].sSliceArgument.uiSliceMode = SM_FIXEDSLCNUM_SLICE;
                params.sSpatialLayers[0].sSliceArgument.uiSliceNum = threads as u32;
            }
            let rc = raw.set_option(ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, (&mut params as *mut SEncParamExt).cast::<c_void>());
            if rc != 0 && threads > 1 {
                // Very small frames cannot split into fixed slices under RC; keep single slice with the rest applied.
                params.sSpatialLayers[0].sSliceArgument.uiSliceMode = SM_SINGLE_SLICE;
                params.sSpatialLayers[0].sSliceArgument.uiSliceNum = 1;
                let rc2 = raw.set_option(ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, (&mut params as *mut SEncParamExt).cast::<c_void>());
                if rc2 != 0 {
                    return Err(format!("OpenH264 set_option(SVC_ENCODE_PARAM_EXT) failed: {rc2}"));
                }
            } else if rc != 0 {
                return Err(format!("OpenH264 set_option(SVC_ENCODE_PARAM_EXT) failed: {rc}"));
            }
        }
        Ok(())
    }

    /// Adjusts the target bitrate (and 1.5x burst ceiling) on the fly without resetting the stream.
    pub fn set_bitrate(&mut self, bps: u32) {
        let bps = bps.clamp(100_000, i32::MAX as u32);
        let max_bps = bps.saturating_mul(3).saturating_div(2).min(i32::MAX as u32);
        let set_target = |raw: &mut openh264::encoder::EncoderRawAPI, v: u32| unsafe {
            let mut all = SBitrateInfo { iLayer: SPATIAL_LAYER_ALL, iBitrate: v as i32 };
            raw.set_option(ENCODER_OPTION_BITRATE, (&mut all as *mut SBitrateInfo).cast::<c_void>());
            let mut l0 = SBitrateInfo { iLayer: SPATIAL_LAYER_0, iBitrate: v as i32 };
            raw.set_option(ENCODER_OPTION_BITRATE, (&mut l0 as *mut SBitrateInfo).cast::<c_void>());
        };
        let set_max = |raw: &mut openh264::encoder::EncoderRawAPI, v: u32| unsafe {
            let mut all = SBitrateInfo { iLayer: SPATIAL_LAYER_ALL, iBitrate: v as i32 };
            raw.set_option(ENCODER_OPTION_MAX_BITRATE, (&mut all as *mut SBitrateInfo).cast::<c_void>());
            let mut l0 = SBitrateInfo { iLayer: SPATIAL_LAYER_0, iBitrate: v as i32 };
            raw.set_option(ENCODER_OPTION_MAX_BITRATE, (&mut l0 as *mut SBitrateInfo).cast::<c_void>());
        };
        let increasing = bps > self.bitrate;
        let raw = unsafe { self.enc.raw_api() };
        if increasing {
            set_max(raw, max_bps);
            set_target(raw, bps);
        } else {
            set_target(raw, bps);
            set_max(raw, max_bps);
        }
        self.bitrate = bps;
    }

    /// Current configured target bitrate in bits per second.
    pub fn bitrate(&self) -> u32 {
        self.bitrate
    }

    /// One picture with a monotonic millisecond timestamp. Returns the Annex-B access unit and whether it is a keyframe.
    pub fn encode_at(&mut self, pic: &I420, key: bool, pts_ms: u64) -> Result<(Vec<u8>, bool), String> {
        if key {
            self.enc.force_intra_frame();
        }
        let bs = self.enc.encode_at(pic, Timestamp::from_millis(pts_ms)).map_err(|e| e.to_string())?;
        let is_key = matches!(bs.frame_type(), FrameType::IDR | FrameType::I);
        Ok((bs.to_vec(), is_key))
    }

    /// One picture using an internal monotonic millisecond clock.
    pub fn encode(&mut self, pic: &I420, key: bool) -> Result<(Vec<u8>, bool), String> {
        let pts = self.next_pts_ms;
        self.next_pts_ms = self.next_pts_ms.saturating_add((1000 / self.fps).max(1) as u64);
        self.encode_at(pic, key, pts)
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

    #[test]
    fn set_bitrate_and_real_timestamps() {
        let (w, h) = (640, 360);
        let mut e = H264::new(w, h, 60, 4_000_000).unwrap();
        let src: Vec<u8> = (0..w * h * 4).map(|i| ((i * 7) % 251) as u8).collect();
        let pic = bgrx_to_i420(&src, w, h, w * 4, w, h);
        let (au0, key0) = e.encode_at(&pic, true, 0).unwrap();
        assert!(key0 && !au0.is_empty());

        e.set_bitrate(1_500_000);
        assert_eq!(e.bitrate(), 1_500_000);
        let (au1, key1) = e.encode_at(&pic, false, 16).unwrap();
        assert!(!key1 && !au1.is_empty());

        e.set_bitrate(3_000_000);
        assert_eq!(e.bitrate(), 3_000_000);
        let (au2, key2) = e.encode_at(&pic, false, 33).unwrap();
        assert!(!key2 && !au2.is_empty());
    }
}
