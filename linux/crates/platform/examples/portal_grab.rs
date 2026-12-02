//! Grabs frames through whatever this session offers (the ScreenCast portal on Wayland) and reports what arrived:
//! `cargo run -p platform --example portal_grab`.
fn main() {
    let cap = platform::capture::Capture::open().expect("screen capture");
    let t = std::time::Instant::now();
    let mut first = None;
    let mut frames = 0;
    let mut last: Option<Vec<u8>> = None;
    while t.elapsed() < std::time::Duration::from_secs(4) {
        if let Some((px, stride)) = cap.grab() {
            first.get_or_insert(t.elapsed());
            if last.as_ref() != Some(&px) {
                frames += 1;
            }
            let lit = px.chunks_exact(4).filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30).count();
            if frames == 1 {
                println!("first frame after {:?}: {:?} px, stride {stride}, {lit} non-black pixels", first.unwrap(), cap.size());
            }
            last = Some(px);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("{frames} distinct frames in 4 s");
}
