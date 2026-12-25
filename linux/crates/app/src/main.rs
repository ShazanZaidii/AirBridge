//! AirBridge for Linux.
//!
//! - `airbridge`: the window (Slint) with the service running behind it.
//! - `airbridge --headless`: no window; prints the pairing link and refuses numeric pairing (nobody to ask).
//! - `--background`: started at login; the window opens without the first-run guide.
//! - `--send-to <device id> <file>…`: sends the files with the running AirBridge (scripts, file managers).
//! - `--show <device id>`: opens that device's screen as soon as it connects (desktop shortcuts, scripts).
//! - `--addr <ip>`, `--link-port <port>`: the address and port to put in the pairing link, when other devices reach
//!   this computer through forwarding (a VM, a router); by default the link names the port this computer listens on.

#[macro_use]
mod words;
#[cfg(target_os = "linux")]
mod iphone;
mod instance;
mod langsearch;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod airweb;
mod batteryshare;
mod callaudio;
mod clip;
mod control;
#[cfg(target_os = "linux")]
mod ghost;
mod mirror;
mod notif;
#[cfg(target_os = "linux")]
mod promirror;
#[cfg(target_os = "linux")]
mod deskshare;
#[cfg(target_os = "linux")]
mod widgets;
mod ringer;
#[cfg(target_os = "linux")]
mod preview;
mod screentime;
mod service;
mod settings;
mod setup;
mod shelf;
mod state;
mod tips;
mod ui;
mod unlock;
mod update;
mod viewer;
mod xfer;

use service::{Command, Notice};
use tokio::sync::mpsc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let addr = service::LinkHint { addr: arg("--addr"), port: arg("--link-port").and_then(|p| p.parse().ok()) };
    // `--airweb-serve <file>…`: AirWeb alone with these files, the link printed (for tools/airwebcheck).
    #[cfg(target_os = "linux")]
    if let Some(i) = args.iter().position(|a| a == "--airweb-serve") {
        let files: Vec<std::path::PathBuf> = args[i + 1..].iter().map(std::path::PathBuf::from).collect();
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async move {
            let Some(s) = airweb::Session::start("AirBridge test".into(), || {}).await else {
                eprintln!("airbridge: no free AirWeb port");
                std::process::exit(1);
            };
            s.add(files);
            println!("{}", s.link());
            while s.running() {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        });
        return;
    }
    // `--desktop-widgets`: the desktop widgets' own process, started by AirBridge (widgets.rs).
    #[cfg(target_os = "linux")]
    if args.iter().any(|a| a == "--desktop-widgets") {
        if let Err(e) = widgets::run() {
            eprintln!("airbridge: desktop widgets: {e}");
        }
        return;
    }
    if args.iter().any(|a| a == "--headless") {
        headless(addr);
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(i) = args.iter().position(|a| a == "--send-to") {
        let (peer, files) = (args.get(i + 1).cloned().unwrap_or_default(), args[i + 2..].to_vec());
        if !instance::send_files(&peer, &files) {
            eprintln!("airbridge: AirBridge isn't running; start it first");
            std::process::exit(1);
        }
        return;
    }
    // Started again from the app menu: the running AirBridge shows its window.
    #[cfg(target_os = "linux")]
    if instance::already_running() {
        return;
    }
    // In every desktop's app menu and search, even as a plain binary.
    // An AppImage runs from a temporary mount: the menu entry must start the AppImage file itself.
    if let Some(exe) = std::env::var("APPIMAGE").ok().or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())) {
        let _ = platform::launcher::install(&platform::launcher::data_dir(), &exe, include_bytes!("../assets/icon-256.png"));
    }
    if let Err(e) = ui::run(addr, args.iter().any(|a| a == "--background"), arg("--show")) {
        eprintln!("airbridge: {e}");
        std::process::exit(1);
    }
}

fn headless(addr: service::LinkHint) {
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
        Notice::Controlling { to } => println!("{}", to.map(|n| format!("Controlling {n}")).unwrap_or_else(|| "Back on this computer".into())),
        Notice::Notifs(_)
        | Notice::MirrorOffer { .. }
        | Notice::Battery { .. }
        | Notice::Call(_)
        | Notice::Renamed { .. }
        | Notice::PeerRenamed { .. }
        | Notice::ScreenTime(_)
        | Notice::AirWeb(_)
        | Notice::ProSetup(_)
        | Notice::ClipboardOff { .. }
        | Notice::UnlockState { .. }
        | Notice::EdgeStatus(_) => {}
        Notice::ConnectFailed { text } => println!("{text}"),
        Notice::Transfer(t) if t.state == xfer::State::Done => println!("{}: {} ({})", if t.incoming { "Received" } else { "Sent" }, t.title, t.device),
        Notice::PromptDone { .. } | Notice::Forgotten { .. } | Notice::Transfer(_) => {}
    };
    if let Err(e) = rt.block_on(service::run(addr, notify, rx)) {
        eprintln!("airbridge: {e}");
        std::process::exit(1);
    }
}
