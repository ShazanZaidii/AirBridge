//! How fast a full-HD screen frame goes through conversion and encoding:
//! `cargo run --release -p media --example bench`.

use media::{encode::H264, scale};
use std::time::Instant;

fn main() {
    let (sw, sh) = (1920usize, 1080usize);
    for (dw, dh) in [(1920usize, 1080usize), (1600, 900)] {
        let mut src = vec![0u8; sw * sh * 4];
        let mut enc = H264::new(dw, dh, 60, 12_000_000).unwrap();
        let n = 180;
        let (mut tc, mut te) = (0f64, 0f64);
        let t = Instant::now();
        for i in 0..n {
            // Worst case: every pixel changes every frame (a moving gradient).
            for (j, p) in src.chunks_mut(4).enumerate() {
                let v = (((j % sw) + i * 13) % 256) as u8;
                p[0] = v;
                p[1] = v / 2;
                p[2] = 255 - v;
            }
            let a = Instant::now();
            let pic = scale::bgrx_to_i420(&src, sw, sh, sw * 4, dw, dh);
            let b = Instant::now();
            enc.encode(&pic, i % 120 == 0).unwrap();
            tc += (b - a).as_secs_f64();
            te += b.elapsed().as_secs_f64();
        }
        let per = (tc + te) * 1000.0 / n as f64;
        println!("{dw}x{dh}: convert {:.1} ms + encode {:.1} ms = {:.1} ms a frame → up to {:.0} fps (wall {:.0} fps incl. test drawing)", tc * 1000.0 / n as f64, te * 1000.0 / n as f64, per, 1000.0 / per, n as f64 / t.elapsed().as_secs_f64());
    }
}
