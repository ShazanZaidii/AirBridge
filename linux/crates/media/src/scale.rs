//! BGRX (what X11 and PipeWire hand out) to RGB at the stream size, averaging the source pixels each output pixel
//! covers, so text stays readable when shrunk.

/// `src` is `sw × sh` pixels of 4 bytes (B, G, R, X) with `stride` bytes per row. Returns `dw × dh × 3` RGB bytes.
pub fn bgrx_to_rgb(src: &[u8], sw: usize, sh: usize, stride: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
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
            let o = (y * dw + x) * 3;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_size_reorders_channels() {
        let src = [10, 20, 30, 0, 40, 50, 60, 0];
        assert_eq!(bgrx_to_rgb(&src, 2, 1, 8, 2, 1), vec![30, 20, 10, 60, 50, 40]);
    }

    #[test]
    fn halving_averages() {
        // 2×2 → 1×1: the average of four pixels.
        let src = [0, 0, 0, 0, 0, 0, 200, 0, /* row 2 */ 0, 0, 100, 0, 0, 0, 100, 0];
        assert_eq!(bgrx_to_rgb(&src, 2, 2, 8, 1, 1), vec![100, 0, 0]);
    }

    #[test]
    fn honours_the_stride() {
        let src = [1, 2, 3, 0, 9, 9, 9, 9, /* padding */ 4, 5, 6, 0, 9, 9, 9, 9];
        assert_eq!(bgrx_to_rgb(&src, 1, 2, 8, 1, 2), vec![3, 2, 1, 6, 5, 4]);
    }
}
