//! AirBridge for Linux.
//!
//! - `airbridge`: the window (Slint) with the service running behind it.
//! - `airbridge --headless`: no window; prints the pairing link and refuses numeric pairing (nobody to ask).
//! - `--background`: started at login; the window opens without the first-run guide.
//! - `--addr <ip>`: the address to put in the pairing link (else devices find this one over mDNS).

mod clip;
mod control;
mod mirror;
mod service;
mod settings;
mod setup;
mod state;
mod ui;

use service::{Command, Notice};
use tokio::sync::mpsc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args.iter().position(|a| a == "--addr").and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "--headless") {
        headless(addr);
    } else if let Err(e) = ui::run(addr, args.iter().any(|a| a == "--background")) {
        eprintln!("airbridge: {e}");
        std::process::exit(1);
    }
}

fn headless(addr: Option<String>) {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (tx, rx) = mpsc::unbounded_channel::<Command>();
    let notify = move |n: Notice| match n {
        Notice::Started { name, port, link, .. } => println!("AirBridge for Linux · {name} · port {port}\nPair: {link}"),
        Notice::Prompt { conn, name, plat, digits } => {
            println!("{name} ({plat}) wants to pair · {digits} · refused in headless mode, use the link");
            let _ = tx.send(Command::Decide { conn, accept: false });
        }
        Notice::Ready { name, plat, .. } => println!("Connected: {name} ({plat})"),
        Notice::Closed { id, unpaired } => println!("{id} {}", if unpaired { "unpaired" } else { "disconnected" }),
        Notice::Controlled { by } => println!("{}", by.map(|n| format!("Controlled by {n}")).unwrap_or_else(|| "Not controlled".into())),
        Notice::PromptDone { .. } | Notice::Forgotten { .. } => {}
    };
    if let Err(e) = rt.block_on(service::run(addr, notify, rx)) {
        eprintln!("airbridge: {e}");
        std::process::exit(1);
    }
}
