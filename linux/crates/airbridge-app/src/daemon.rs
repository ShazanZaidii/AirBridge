//! Runs the host: store, port, mDNS, pairing link, and the event loop.

use airbridge_net::host::{bind, serve, Event, HostConfig, Sessions};
use airbridge_net::mdns::Advert;
use airbridge_net::store::{default_dir, Store};
use airbridge_protocol::consts::{caps, PLATFORM};
use airbridge_protocol::link::PairLink;
use airbridge_session::{HostPairing, Identity};
use rand::RngCore;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// What this build can do; grows as features land (§3.1).
const CAPS: &[&str] = &[caps::CLIP];

pub async fn run(addr: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::open(&default_dir())?;
    let me = Identity {
        id: store.me.id.clone(),
        name: store.me.name.clone(),
        plat: PLATFORM.into(),
        app: env!("CARGO_PKG_VERSION").into(),
        caps: CAPS.iter().map(|s| s.to_string()).collect(),
    };
    let mut secret = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    let (listener, port) = bind().await?;
    let _advert = Advert::start(&me.id, &me.name, port).map_err(|e| eprintln!("mDNS unavailable: {e}")).ok();
    let link = PairLink { id: me.id.clone(), name: me.name.clone(), plat: PLATFORM.into(), addr, port: Some(port), secret };
    println!("AirBridge for Linux · {} · port {port}", me.name);
    println!("Pair: {}", link.to_url());

    let cfg = HostConfig {
        me,
        store: Arc::new(Mutex::new(store)),
        pairing: Arc::new(Mutex::new(HostPairing { qr_secret: Some(secret), confirm: true })),
    };
    let (tx, mut events) = mpsc::unbounded_channel();
    let sessions = Sessions::default();
    tokio::spawn(serve(listener, cfg, tx, sessions.clone()));

    while let Some(ev) = events.recv().await {
        match ev {
            Event::PairRequest { conn, peer, digits } => {
                // Headless: no one to ask, so numeric pairing is refused; pair with the link instead.
                println!("{} ({}) wants to pair · {digits} · refused in headless mode, use the link", peer.name, peer.plat);
                sessions.decide(conn, false);
            }
            Event::Ready { peer, paired_now } => {
                println!("{} {} ({})", if paired_now { "Paired with" } else { "Connected:" }, peer.name, peer.plat);
            }
            Event::Message { peer, msg } => println!("{peer}: {msg}"),
            Event::Binary { peer, frame } => println!("{peer}: binary frame, {} bytes", frame.len()),
            Event::Closed { peer, unpaired } => println!("{peer} {}", if unpaired { "unpaired" } else { "disconnected" }),
        }
    }
    Ok(())
}
