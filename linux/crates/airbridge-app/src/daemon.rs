//! Runs the host: store, port, mDNS, pairing link, and the event loop.

use airbridge_net::host::{bind, serve, Event, HostConfig, Sessions};
use airbridge_net::mdns::Advert;
use airbridge_net::store::{default_dir, Store};
use airbridge_protocol::consts::{caps, PLATFORM};
use airbridge_protocol::link::PairLink;
use airbridge_session::{HostPairing, Identity};
use rand::RngCore;
use std::collections::HashMap;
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
    let peer_caps: Arc<Mutex<HashMap<String, Vec<String>>>> = Arc::default();
    tokio::spawn(serve(listener, cfg, tx, sessions.clone()));

    // §5: local copies go to every ready session that takes clipboard text.
    let (clip_out, mut clip_rx) = mpsc::unbounded_channel();
    let clip = crate::clip::start(clip_out);
    {
        let (sessions, peer_caps) = (sessions.clone(), peer_caps.clone());
        tokio::spawn(async move {
            while let Some(m) = clip_rx.recv().await {
                let to: Vec<String> = peer_caps.lock().unwrap().iter().filter(|(_, c)| c.iter().any(|x| x == caps::CLIP)).map(|(id, _)| id.clone()).collect();
                for id in to {
                    sessions.send(&id, m.clone());
                }
            }
        });
    }

    while let Some(ev) = events.recv().await {
        match ev {
            Event::PairRequest { conn, peer, digits } => {
                // Headless: no one to ask, so numeric pairing is refused; pair with the link instead.
                println!("{} ({}) wants to pair · {digits} · refused in headless mode, use the link", peer.name, peer.plat);
                sessions.decide(conn, false);
            }
            Event::Ready { peer, paired_now } => {
                peer_caps.lock().unwrap().insert(peer.id.clone(), peer.caps.clone());
                println!("{} {} ({})", if paired_now { "Paired with" } else { "Connected:" }, peer.name, peer.plat);
            }
            Event::Message { peer, msg } => match msg.get("t").and_then(|t| t.as_str()) {
                Some("clip") => clip.received(msg),
                _ => println!("{peer}: {msg}"),
            },
            Event::Binary { peer, frame } => println!("{peer}: binary frame, {} bytes", frame.len()),
            Event::Closed { peer, unpaired } => {
                peer_caps.lock().unwrap().remove(&peer);
                println!("{peer} {}", if unpaired { "unpaired" } else { "disconnected" });
            }
        }
    }
    Ok(())
}
