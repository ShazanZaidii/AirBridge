//! The background service: store, port, mDNS, pairing link, the host's events, clipboard sync. It reports to the
//! front end (window or terminal) through [`Notice`]s and takes [`Command`]s back.

use airbridge_net::host::{bind, serve, Event, HostConfig, Sessions};
use airbridge_net::mdns::Advert;
use airbridge_net::store::{default_dir, Store};
use airbridge_protocol::consts::{caps, PLATFORM};
use airbridge_protocol::link::PairLink;
use airbridge_protocol::message::msg;
use airbridge_session::{HostPairing, Identity};
use rand::RngCore;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// What this build can do; grows as features land (§3.1).
const CAPS: &[&str] = &[caps::CLIP];

/// For the front end.
#[derive(Debug, Clone)]
pub enum Notice {
    /// Running: this device's name, the port, the pairing link, and the paired devices `(id, name, plat)`.
    Started { name: String, port: u16, link: String, paired: Vec<(String, String, String)> },
    /// A device wants to pair: show the digits, answer with [`Command::Decide`].
    Prompt { conn: u64, name: String, plat: String, digits: String },
    PromptDone { conn: u64 },
    Ready { id: String, name: String, plat: String },
    Closed { id: String, unpaired: bool },
    Forgotten { id: String },
}

/// From the front end.
#[derive(Debug)]
pub enum Command {
    Decide { conn: u64, accept: bool },
    /// Unpair: tell the device if it is connected, then delete its key.
    Forget { id: String },
}

pub async fn run(addr: Option<String>, notify: impl Fn(Notice) + Send + Sync + 'static, mut commands: mpsc::UnboundedReceiver<Command>) -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::open(&default_dir())?;
    let me = Identity {
        id: store.me.id.clone(),
        name: store.me.name.clone(),
        plat: PLATFORM.into(),
        app: env!("CARGO_PKG_VERSION").into(),
        caps: CAPS.iter().map(|s| s.to_string()).collect(),
    };
    let paired = store.peers().map(|(id, p)| (id.clone(), p.name.clone(), p.plat.clone())).collect();
    let mut secret = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    let (listener, port) = bind().await?;
    let _advert = Advert::start(&me.id, &me.name, port).map_err(|e| eprintln!("airbridge: mDNS unavailable: {e}")).ok();
    let link = PairLink { id: me.id.clone(), name: me.name.clone(), plat: PLATFORM.into(), addr, port: Some(port), secret };
    notify(Notice::Started { name: me.name.clone(), port, link: link.to_url(), paired });

    let store = Arc::new(Mutex::new(store));
    let cfg = HostConfig { me, store: store.clone(), pairing: Arc::new(Mutex::new(HostPairing { qr_secret: Some(secret), confirm: true })) };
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

    loop {
        tokio::select! {
            ev = events.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    Event::PairRequest { conn, peer, digits } => notify(Notice::Prompt { conn, name: peer.name, plat: peer.plat, digits }),
                    Event::Ready { peer, .. } => {
                        peer_caps.lock().unwrap().insert(peer.id.clone(), peer.caps.clone());
                        notify(Notice::Ready { id: peer.id, name: peer.name, plat: peer.plat });
                    }
                    Event::Message { msg, .. } if msg.get("t").and_then(|t| t.as_str()) == Some("clip") => clip.received(msg),
                    Event::Message { .. } | Event::Binary { .. } => {} // not handled by this build yet
                    Event::Closed { peer, unpaired } => {
                        peer_caps.lock().unwrap().remove(&peer);
                        notify(Notice::Closed { id: peer, unpaired });
                    }
                }
            }
            cmd = commands.recv() => {
                match cmd {
                    Some(Command::Decide { conn, accept }) => {
                        sessions.decide(conn, accept);
                        notify(Notice::PromptDone { conn });
                    }
                    Some(Command::Forget { id }) => {
                        // §3.5: tell it first if it is connected, then forget locally.
                        sessions.send(&id, msg("unpair").build());
                        sessions.disconnect(&id);
                        let _ = store.lock().unwrap().forget(&id);
                        notify(Notice::Forgotten { id });
                    }
                    None => {}
                }
            }
        }
    }
    Ok(())
}
