//! AirBridge for Linux.
//!
//! `airbridge --headless [--addr <ip>]`: host only, no window. Prints the pairing link (open it on a Mac, or scan it
//! as a QR on a phone) and logs what paired devices send. The desktop UI arrives with the Slint front end.

mod clip;
mod daemon;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args.iter().position(|a| a == "--addr").and_then(|i| args.get(i + 1)).cloned();
    if !args.iter().any(|a| a == "--headless") {
        eprintln!("The desktop UI isn't built yet. Run with --headless to host without a window.");
        std::process::exit(2);
    }
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(e) = rt.block_on(daemon::run(addr)) {
        eprintln!("airbridge: {e}");
        std::process::exit(1);
    }
}
