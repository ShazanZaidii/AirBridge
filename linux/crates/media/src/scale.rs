//! BGRX (what X11 and PipeWire hand out) straight to the encoder's I420 (BT.601 limited range, like the other
//! platforms' encoders) at the stream size, in one pass, spread over the CPU's cores. When shrinking, each output
//! pixel averages the source pixels it covers, so text stays readable.

/// A picture in I420: full-size luma, quarter-size chroma planes.
pub struct I420 {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

#[inline]
fn yuv(r: u32, g: u32, b: u32) -> (u8, u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (y.clamp(0, 255) as u8, u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// A BGRX picture and the size it is being scaled to.
#[derive(Clone, Copy)]
struct Src<'a> {
    px: &'a [u8],
    sw: usize,
    sh: usize,
    stride: usize,
    dw: usize,
    dh: usize,
}

/// The average (R, G, B) of the source pixels output pixel (x, y) covers.
#[inline]
fn sample(s: Src, x: usize, y: usize) -> (u32, u32, u32) {
    let Src { px: src, sw, sh, stride, dw, dh } = s;
    if sw == dw && sh == dh {
        let p = y * stride + x * 4;
        return (src[p + 2] as u32, src[p + 1] as u32, src[p] as u32);
    }
    let (x0, y0) = (x * sw / dw, y * sh / dh);
    let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
    let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for yy in y0..y1 {
        let row = yy * stride;
        for xx in x0..x1 {
            let p = row + xx * 4;
            b += src[p] as u32;
            g += src[p + 1] as u32;
            r += src[p + 2] as u32;
            n += 1;
        }
    }
    (r / n, g / n, b / n)
}

/// `src` is `sw × sh` BGRX with `stride` bytes per row; `dw`, `dh` must be even.
pub fn bgrx_to_i420(src: &[u8], sw: usize, sh: usize, stride: usize, dw: usize, dh: usize) -> I420 {
    let (cw, ch) = (dw / 2, dh / 2);
    let mut y = vec![0u8; dw * dh];
    let mut u = vec![0u8; cw * ch];
    let mut v = vec![0u8; cw * ch];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
    let rows_per = ch.div_ceil(threads).max(1); // in chroma rows (two luma rows each)
    let pic = Src { px: src, sw, sh, stride, dw, dh };
    std::thread::scope(|s| {
        for (band, ((ys, us), vs)) in y.chunks_mut(rows_per * 2 * dw).zip(u.chunks_mut(rows_per * cw)).zip(v.chunks_mut(rows_per * cw)).enumerate() {
            let start = band * rows_per; // first chroma row of this band
            s.spawn(move || {
                for cy in 0..us.len() / cw {
                    let ry = (start + cy) * 2;
                    for cx in 0..cw {
                        let rx = cx * 2;
                        let (mut su, mut sv) = (0u32, 0u32);
                        for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                            let (r, g, b) = sample(pic, rx + dx, ry + dy);
                            let (yy, uu, vv) = yuv(r, g, b);
                            ys[(cy * 2 + dy) * dw + rx + dx] = yy;
                            su += uu as u32;
                            sv += vv as u32;
                        }
                        us[cy * cw + cx] = (su / 4) as u8;
                        vs[cy * cw + cx] = (sv / 4) as u8;
                    }
                }
            });
        }
    });
    I420 { w: dw, h: dh, y, u, v }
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
        let (w, h, stride) = (4usize, 64usize, 24usize);
        let mut src = vec![0u8; stride * h];
        for row in 0..h {
            for x in 0..w {
                src[row * stride + x * 4 + 1] = (row * 4) as u8; // green ramps down the rows
            }
        }
        let p = bgrx_to_i420(&src, w, h, stride, w, h);
        for row in 1..h {
            assert!(p.y[row * w] >= p.y[(row - 1) * w], "row {row} out of order");
        }
    }
}
