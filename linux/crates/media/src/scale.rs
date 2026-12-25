//! BGRX/RGBX (what X11 and PipeWire hand out) straight to the encoder's I420 (BT.601 limited range, like the other
//! platforms' encoders) at the stream size, in one pass. Buffers and scaling tables are reused across frames, 1:1
//! conversion avoids all divisions and branches, and chroma is computed once per 2×2 block.

use std::sync::{Arc, Condvar, Mutex};

/// A picture in I420: full-size luma, quarter-size chroma planes.
pub struct I420 {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    pub fn new(w: usize, h: usize) -> I420 {
        let (cw, ch) = (w / 2, h / 2);
        I420 { w, h, y: vec![16u8; w * h], u: vec![128u8; cw * ch], v: vec![128u8; cw * ch] }
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        let (cw, ch) = (w / 2, h / 2);
        self.w = w;
        self.h = h;
        if self.y.len() != w * h {
            self.y.resize(w * h, 16);
        }
        if self.u.len() != cw * ch {
            self.u.resize(cw * ch, 128);
        }
        if self.v.len() != cw * ch {
            self.v.resize(cw * ch, 128);
        }
    }
}

/// Precomputed integer-floor division reciprocals: `(sum * INV_TABLE[n]) >> 16 == sum / n` for all `sum <= 255 * n`
/// and `1 <= n <= 256`.
const INV_TABLE: [u32; 257] = {
    let mut t = [0u32; 257];
    let mut n = 1usize;
    while n <= 256 {
        t[n] = (65536 + n as u32 - 1) / n as u32;
        n += 1;
    }
    t
};

#[inline(always)]
fn div_n(sum: u32, n: u32) -> u32 {
    if (n as usize) < INV_TABLE.len() {
        (sum * INV_TABLE[n as usize]) >> 16
    } else {
        sum / n
    }
}

#[inline(always)]
fn luma(r: i32, g: i32, b: i32) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
}

#[inline(always)]
fn chroma_block(sr: i32, sg: i32, sb: i32) -> (u8, u8) {
    let u = (((-38 * sr - 74 * sg + 112 * sb + 512) >> 10) + 128) as u8;
    let v = (((112 * sr - 94 * sg - 18 * sb + 512) >> 10) + 128) as u8;
    (u, v)
}

#[inline(always)]
fn read_rgb<const SWAP_RB: bool>(src: &[u8], off: usize) -> (i32, i32, i32) {
    if SWAP_RB {
        (src[off] as i32, src[off + 1] as i32, src[off + 2] as i32)
    } else {
        (src[off + 2] as i32, src[off + 1] as i32, src[off] as i32)
    }
}

/// 1:1 fast path: zero divisions, zero branches in the inner loop, chroma computed once per 2×2 block.
fn convert_1to1_band<const SWAP_RB: bool>(
    src: &[u8],
    stride: usize,
    w: usize,
    cy_start: usize,
    cy_end: usize,
    y_out: &mut [u8],
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    let cw = w / 2;
    for cy in cy_start..cy_end {
        let local_cy = cy - cy_start;
        let ry0 = cy * 2;
        let s0 = &src[ry0 * stride..ry0 * stride + w * 4];
        let s1 = &src[(ry0 + 1) * stride..(ry0 + 1) * stride + w * 4];
        let y0_off = local_cy * 2 * w;
        let y1_off = y0_off + w;
        let c_off = local_cy * cw;
        for cx in 0..cw {
            let x0 = cx * 2;
            let p0 = x0 * 4;
            let p1 = p0 + 4;

            let (r00, g00, b00) = read_rgb::<SWAP_RB>(s0, p0);
            let (r01, g01, b01) = read_rgb::<SWAP_RB>(s0, p1);
            let (r10, g10, b10) = read_rgb::<SWAP_RB>(s1, p0);
            let (r11, g11, b11) = read_rgb::<SWAP_RB>(s1, p1);

            y_out[y0_off + x0] = luma(r00, g00, b00);
            y_out[y0_off + x0 + 1] = luma(r01, g01, b01);
            y_out[y1_off + x0] = luma(r10, g10, b10);
            y_out[y1_off + x0 + 1] = luma(r11, g11, b11);

            let (u, v) = chroma_block(r00 + r01 + r10 + r11, g00 + g01 + g10 + g11, b00 + b01 + b10 + b11);
            u_out[c_off + cx] = u;
            v_out[c_off + cx] = v;
        }
    }
}

#[inline(always)]
fn sample_box<const SWAP_RB: bool>(src: &[u8], stride: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> (i32, i32, i32) {
    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
    for yy in y0..y1 {
        let row = yy * stride;
        for xx in x0..x1 {
            let p = row + xx * 4;
            if SWAP_RB {
                r += src[p] as u32;
                g += src[p + 1] as u32;
                b += src[p + 2] as u32;
            } else {
                b += src[p] as u32;
                g += src[p + 1] as u32;
                r += src[p + 2] as u32;
            }
        }
    }
    let n = ((x1 - x0) * (y1 - y0)) as u32;
    (div_n(r, n) as i32, div_n(g, n) as i32, div_n(b, n) as i32)
}

/// Downscaling path using precomputed row/column span tables (zero divisions in the inner loop) and 1 chroma
/// calculation per 2×2 output block.
#[allow(clippy::too_many_arguments)]
fn convert_scale_band<const SWAP_RB: bool>(
    src: &[u8],
    stride: usize,
    dw: usize,
    x_ranges: &[(usize, usize)],
    y_ranges: &[(usize, usize)],
    cy_start: usize,
    cy_end: usize,
    y_out: &mut [u8],
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    let cw = dw / 2;
    for cy in cy_start..cy_end {
        let local_cy = cy - cy_start;
        let (y0a, y1a) = y_ranges[cy * 2];
        let (y0b, y1b) = y_ranges[cy * 2 + 1];
        let y0_off = local_cy * 2 * dw;
        let y1_off = y0_off + dw;
        let c_off = local_cy * cw;
        for cx in 0..cw {
            let x0 = cx * 2;
            let (xa0, xa1) = x_ranges[x0];
            let (xb0, xb1) = x_ranges[x0 + 1];

            let (r00, g00, b00) = sample_box::<SWAP_RB>(src, stride, xa0, xa1, y0a, y1a);
            let (r01, g01, b01) = sample_box::<SWAP_RB>(src, stride, xb0, xb1, y0a, y1a);
            let (r10, g10, b10) = sample_box::<SWAP_RB>(src, stride, xa0, xa1, y0b, y1b);
            let (r11, g11, b11) = sample_box::<SWAP_RB>(src, stride, xb0, xb1, y0b, y1b);

            y_out[y0_off + x0] = luma(r00, g00, b00);
            y_out[y0_off + x0 + 1] = luma(r01, g01, b01);
            y_out[y1_off + x0] = luma(r10, g10, b10);
            y_out[y1_off + x0 + 1] = luma(r11, g11, b11);

            let (u, v) = chroma_block(r00 + r01 + r10 + r11, g00 + g01 + g10 + g11, b00 + b01 + b10 + b11);
            u_out[c_off + cx] = u;
            v_out[c_off + cx] = v;
        }
    }
}

fn build_ranges(src_len: usize, dst_len: usize) -> Vec<(usize, usize)> {
    (0..dst_len)
        .map(|i| {
            let a = i * src_len / dst_len;
            let b = ((i + 1) * src_len / dst_len).max(a + 1).min(src_len);
            (a, b)
        })
        .collect()
}

/// One work item dispatched to the persistent worker pool during `Scaler::convert`.
/// SAFETY: `Scaler::convert` blocks until `pending == 0`, so all pointers remain valid and disjoint across bands
/// for the entire duration of each job.
#[derive(Clone, Copy)]
struct Job {
    src: *const u8,
    src_len: usize,
    stride: usize,
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    swap_rb: bool,
    x_ranges: *const (usize, usize),
    x_len: usize,
    y_ranges: *const (usize, usize),
    y_len: usize,
    y_out: *mut u8,
    u_out: *mut u8,
    v_out: *mut u8,
    total_bands: usize,
}

unsafe impl Send for Job {}
unsafe impl Sync for Job {}

struct PoolState {
    gen: u64,
    job: Option<Job>,
    pending: usize,
    shutdown: bool,
}

/// Reusable BGRX/RGBX → I420 scaler with cached lookup tables and a persistent worker pool (zero thread spawns and
/// zero buffer allocations per frame).
pub struct Scaler {
    dims: (usize, usize, usize, usize),
    x_ranges: Vec<(usize, usize)>,
    y_ranges: Vec<(usize, usize)>,
    threads: usize,
    pool: Arc<(Mutex<PoolState>, Condvar, Condvar)>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Default for Scaler {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        {
            let mut st = self.pool.0.lock().unwrap();
            st.shutdown = true;
            st.gen += 1;
            self.pool.1.notify_all();
        }
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

impl Scaler {
    pub fn new() -> Scaler {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
        let pool = Arc::new((
            Mutex::new(PoolState { gen: 0, job: None, pending: 0, shutdown: false }),
            Condvar::new(),
            Condvar::new(),
        ));
        let mut workers = Vec::with_capacity(threads.saturating_sub(1));
        for band in 1..threads {
            let pool = pool.clone();
            if let Ok(h) = std::thread::Builder::new().name(format!("scale-{band}")).spawn(move || {
                let mut seen = 0u64;
                loop {
                    let job = {
                        let mut st = pool.0.lock().unwrap();
                        while st.gen == seen && !st.shutdown {
                            st = pool.1.wait(st).unwrap();
                        }
                        if st.shutdown {
                            return;
                        }
                        seen = st.gen;
                        st.job
                    };
                    if let Some(j) = job {
                        unsafe { run_band(j, band) };
                        let mut st = pool.0.lock().unwrap();
                        st.pending -= 1;
                        if st.pending == 0 {
                            pool.2.notify_one();
                        }
                    }
                }
            }) {
                workers.push(h);
            }
        }
        let actual_threads = workers.len() + 1;
        Scaler { dims: (0, 0, 0, 0), x_ranges: Vec::new(), y_ranges: Vec::new(), threads: actual_threads, pool, workers }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn convert(&mut self, src: &[u8], sw: usize, sh: usize, stride: usize, dw: usize, dh: usize, swap_rb: bool, out: &mut I420) {
        out.resize(dw, dh);
        if dw == 0 || dh == 0 || sw == 0 || sh == 0 {
            return;
        }
        let one_to_one = sw == dw && sh == dh;
        if !one_to_one && self.dims != (sw, sh, dw, dh) {
            self.x_ranges = build_ranges(sw, dw);
            self.y_ranges = build_ranges(sh, dh);
            self.dims = (sw, sh, dw, dh);
        }
        let ch = dh / 2;
        if self.threads <= 1 || ch < 32 {
            run_slice(src, sw, sh, stride, dw, dh, swap_rb, &self.x_ranges, &self.y_ranges, 0, ch, &mut out.y, &mut out.u, &mut out.v);
            return;
        }
        let job = Job {
            src: src.as_ptr(),
            src_len: src.len(),
            stride,
            sw,
            sh,
            dw,
            dh,
            swap_rb,
            x_ranges: self.x_ranges.as_ptr(),
            x_len: self.x_ranges.len(),
            y_ranges: self.y_ranges.as_ptr(),
            y_len: self.y_ranges.len(),
            y_out: out.y.as_mut_ptr(),
            u_out: out.u.as_mut_ptr(),
            v_out: out.v.as_mut_ptr(),
            total_bands: self.threads,
        };
        {
            let mut st = self.pool.0.lock().unwrap();
            st.job = Some(job);
            st.pending = self.threads - 1;
            st.gen += 1;
            self.pool.1.notify_all();
        }
        // Calling thread handles band 0 while helpers run bands 1..threads.
        unsafe { run_band(job, 0) };
        let mut st = self.pool.0.lock().unwrap();
        while st.pending > 0 {
            st = self.pool.2.wait(st).unwrap();
        }
        st.job = None;
    }
}

unsafe fn run_band(j: Job, band: usize) {
    let ch = j.dh / 2;
    let cw = j.dw / 2;
    let rows_per = ch.div_ceil(j.total_bands).max(1);
    let cy_start = (band * rows_per).min(ch);
    let cy_end = (cy_start + rows_per).min(ch);
    if cy_start >= cy_end {
        return;
    }
    let band_ch = cy_end - cy_start;
    let src = std::slice::from_raw_parts(j.src, j.src_len);
    let x_ranges = if j.x_len == 0 { &[] } else { std::slice::from_raw_parts(j.x_ranges, j.x_len) };
    let y_ranges = if j.y_len == 0 { &[] } else { std::slice::from_raw_parts(j.y_ranges, j.y_len) };
    let y_out = std::slice::from_raw_parts_mut(j.y_out.add(cy_start * 2 * j.dw), band_ch * 2 * j.dw);
    let u_out = std::slice::from_raw_parts_mut(j.u_out.add(cy_start * cw), band_ch * cw);
    let v_out = std::slice::from_raw_parts_mut(j.v_out.add(cy_start * cw), band_ch * cw);
    run_slice(src, j.sw, j.sh, j.stride, j.dw, j.dh, j.swap_rb, x_ranges, y_ranges, cy_start, cy_end, y_out, u_out, v_out);
}

#[allow(clippy::too_many_arguments)]
fn run_slice(
    src: &[u8],
    sw: usize,
    sh: usize,
    stride: usize,
    dw: usize,
    dh: usize,
    swap_rb: bool,
    x_ranges: &[(usize, usize)],
    y_ranges: &[(usize, usize)],
    cy_start: usize,
    cy_end: usize,
    y_out: &mut [u8],
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    if sw == dw && sh == dh {
        if swap_rb {
            convert_1to1_band::<true>(src, stride, dw, cy_start, cy_end, y_out, u_out, v_out);
        } else {
            convert_1to1_band::<false>(src, stride, dw, cy_start, cy_end, y_out, u_out, v_out);
        }
    } else if swap_rb {
        convert_scale_band::<true>(src, stride, dw, x_ranges, y_ranges, cy_start, cy_end, y_out, u_out, v_out);
    } else {
        convert_scale_band::<false>(src, stride, dw, x_ranges, y_ranges, cy_start, cy_end, y_out, u_out, v_out);
    }
}

/// Converts `sw × sh` BGRX (or RGBX when `swap_rb`) into an existing [`I420`] buffer (reusing its allocations).
#[allow(clippy::too_many_arguments)]
pub fn bgrx_to_i420_into(src: &[u8], sw: usize, sh: usize, stride: usize, dw: usize, dh: usize, swap_rb: bool, out: &mut I420) {
    out.resize(dw, dh);
    if dw == 0 || dh == 0 || sw == 0 || sh == 0 {
        return;
    }
    let ch = dh / 2;
    if sw == dw && sh == dh {
        run_slice(src, sw, sh, stride, dw, dh, swap_rb, &[], &[], 0, ch, &mut out.y, &mut out.u, &mut out.v);
    } else {
        let x_ranges = build_ranges(sw, dw);
        let y_ranges = build_ranges(sh, dh);
        run_slice(src, sw, sh, stride, dw, dh, swap_rb, &x_ranges, &y_ranges, 0, ch, &mut out.y, &mut out.u, &mut out.v);
    }
}

/// `src` is `sw × sh` BGRX with `stride` bytes per row; `dw`, `dh` must be even.
pub fn bgrx_to_i420(src: &[u8], sw: usize, sh: usize, stride: usize, dw: usize, dh: usize) -> I420 {
    let mut out = I420::new(dw, dh);
    bgrx_to_i420_into(src, sw, sh, stride, dw, dh, false, &mut out);
    out
}

impl openh264::formats::YUVSource for I420 {
    fn dimensions(&self) -> (usize, usize) {
        (self.w, self.h)
    }
    fn strides(&self) -> (usize, usize, usize) {
        (self.w, self.w / 2, self.w / 2)
    }
    fn y(&self) -> &[u8] {
        &self.y
    }
    fn u(&self) -> &[u8] {
        &self.u
    }
    fn v(&self) -> &[u8] {
        &self.v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, bgr: [u8; 3]) -> Vec<u8> {
        (0..w * h).flat_map(|_| [bgr[0], bgr[1], bgr[2], 0]).collect()
    }

    #[test]
    fn black_white_and_red() {
        let p = bgrx_to_i420(&solid(4, 4, [0, 0, 0]), 4, 4, 16, 4, 4);
        assert!(p.y.iter().all(|&v| v == 16) && p.u.iter().all(|&v| v == 128), "black is Y 16, neutral chroma");
        let p = bgrx_to_i420(&solid(4, 4, [255, 255, 255]), 4, 4, 16, 4, 4);
        assert!(p.y.iter().all(|&v| v == 235), "white is Y 235");
        let p = bgrx_to_i420(&solid(4, 4, [0, 0, 255]), 4, 4, 16, 4, 4);
        assert_eq!((p.y[0], p.u[0], p.v[0]), (82, 90, 240), "pure red, BT.601");
    }

    #[test]
    fn shrinking_averages_and_sizes() {
        // Left half black, right half white, 8×2 → 4×2: two black then two white columns.
        let mut src = solid(8, 2, [0, 0, 0]);
        for row in 0..2 {
            for x in 4..8 {
                let p = row * 32 + x * 4;
                src[p..p + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let p = bgrx_to_i420(&src, 8, 2, 32, 4, 2);
        assert_eq!((p.y.len(), p.u.len()), (8, 2));
        assert_eq!(&p.y[..4], &[16, 16, 235, 235]);
    }

    #[test]
    fn honours_the_stride_and_splits_across_threads() {
        // A tall picture with row padding: every row must land in place whatever the thread split.
        let (w, h, stride) = (4usize, 128usize, 24usize);
        let mut src = vec![0u8; stride * h];
        for row in 0..h {
            for x in 0..w {
                src[row * stride + x * 4 + 1] = (row * 2) as u8; // green ramps down the rows
            }
        }
        let mut scaler = Scaler::new();
        let mut p = I420::new(w, h);
        scaler.convert(&src, w, h, stride, w, h, false, &mut p);
        for row in 1..h {
            assert!(p.y[row * w] >= p.y[(row - 1) * w], "row {row} out of order");
        }
    }

    #[test]
    fn swap_rb_and_scaler_reuse() {
        // Pure red in RGBX is [255, 0, 0, 0]; with swap_rb=true it must match BGRX [0, 0, 255, 0].
        let (w, h) = (160, 128);
        let rgbx = solid(w, h, [255, 0, 0]);
        let mut scaler = Scaler::new();
        let mut out = I420::new(w, h);
        let y_ptr = out.y.as_ptr();
        scaler.convert(&rgbx, w, h, w * 4, w, h, true, &mut out);
        assert_eq!(out.y.as_ptr(), y_ptr, "reuses existing Y buffer");
        assert_eq!((out.y[0], out.u[0], out.v[0]), (82, 90, 240));
        // Downscaled RGBX must also yield pure red.
        let mut small = I420::new(80, 64);
        scaler.convert(&rgbx, w, h, w * 4, 80, 64, true, &mut small);
        assert_eq!((small.y[0], small.u[0], small.v[0]), (82, 90, 240));
    }
}
