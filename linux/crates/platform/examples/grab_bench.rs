//! How long a full-screen grab takes: `DISPLAY=:0 cargo run --release -p platform --example grab_bench`.
fn main() {
    let cap = platform::capture::X11Capture::open().expect("X11");
    let n = 60;
    let t = std::time::Instant::now();
    for _ in 0..n {
        cap.grab().expect("grab");
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    println!("{}x{}: {ms:.1} ms a grab ({:.0} grabs/s)", cap.w, cap.h, 1000.0 / ms);
}
