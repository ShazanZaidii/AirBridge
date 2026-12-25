//! Paired iPhones over Bluetooth (docs/protocol.md §17): waking AirBridge there when something was copied here, and
//! showing the iPhone's own notifications and calls like an Android phone's. The iPhone appears to the notification code
//! as a second device "<id>/bt", because its Wi-Fi session comes and goes with the app and this doesn't.

use crate::notif::ToNotif;
use features::ancs::{self, Ancs, Out};
use net::{host::Sessions, store::Store};
use platform::iphone::{Cmd, Event};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToPhone {
    /// The newest copied text, for iPhones that aren't connected.
    Clip(Value),
    /// A device's session is ready.
    Ready(String),
    /// Paired devices or the switch changed.
    Refresh,
    /// A command for an iPhone's notification or call (from the notification code).
    Command { peer: String, msg: Value },
}

pub fn tag(id: &str) -> Vec<u8> {
    Sha256::digest(format!("airbridge-wake|{id}").as_bytes())[..16].to_vec()
}

/// The name the notification code knows this iPhone's Bluetooth side by.
pub fn alias(id: &str) -> String {
    format!("{id}/bt")
}

struct Phone {
    id: String,
    ancs: Ancs,
}

pub async fn run(me: String, store: Arc<Mutex<Store>>, sessions: Sessions, to_notif: mpsc::UnboundedSender<ToNotif>, mut rx: mpsc::UnboundedReceiver<ToPhone>) {
    let iphones = || -> Vec<(String, String)> { store.lock().unwrap().peers().filter(|(_, p)| p.plat == "ios").map(|(i, p)| (i.to_string(), p.name.clone())).collect() };
    let wanted = || {
        let s = crate::settings::load(&net::store::default_dir());
        s.iphone_alerts && (s.phone_notifs || s.phone_calls)
    };
    let mut bt: Option<mpsc::UnboundedSender<Cmd>> = None;
    let (ev_tx, mut ev) = mpsc::unbounded_channel::<Event>();
    let (down_tx, mut down) = mpsc::unbounded_channel::<()>();
    let mut held: HashMap<String, Value> = HashMap::new();
    let mut phones: HashMap<String, Phone> = HashMap::new(); // BlueZ device → iPhone
    let mut last_wake: Option<Instant> = None;
    let mut retry = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _ = retry.tick() => {
                // Bluetooth may be switched on later, or an iPhone paired: look again now and then.
                if bt.is_none() && !iphones().is_empty() {
                    let (tx, cmd_rx) = mpsc::unbounded_channel();
                    let (ev, down, t) = (ev_tx.clone(), down_tx.clone(), tag(&me));
                    tokio::spawn(async move {
                        if let Err(e) = platform::iphone::run(t, (ancs::NOTIFICATION_SOURCE, ancs::CONTROL_POINT, ancs::DATA_SOURCE), ev, cmd_rx).await {
                            eprintln!("airbridge: waking iPhones is off: {e}");
                            tokio::time::sleep(Duration::from_secs(300)).await;
                        }
                        let _ = down.send(());
                    });
                    bt = Some(tx);
                }
            }
            _ = down.recv() => bt = None,
            m = rx.recv() => match m {
                None => return,
                Some(ToPhone::Clip(m)) => {
                    let live = sessions.connected();
                    let asleep: Vec<String> = iphones()
                        .into_iter()
                        .map(|p| p.0)
                        .filter(|id| !live.contains(id) && !store.lock().unwrap().is_clipboard_off(id))
                        .collect();
                    if asleep.is_empty() { continue; }
                    for id in asleep { held.insert(id, m.clone()); }
                    if let Some(b) = &bt {
                        // iOS gives each wake a few seconds: the one just sent collects this copy too.
                        if last_wake.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                            last_wake = Some(Instant::now());
                            let _ = b.send(Cmd::Wake);
                        }
                    }
                }
                Some(ToPhone::Ready(id)) => {
                    if let Some(m) = held.remove(&id) {
                        if !store.lock().unwrap().is_clipboard_off(&id) {
                            sessions.send(&id, m);
                        }
                    }
                }
                Some(ToPhone::Refresh) => {
                    if wanted() {
                        if let Some(b) = &bt { for d in phones.keys() { let _ = b.send(Cmd::Read { device: d.clone() }); } }
                    } else {
                        for p in phones.values() { let _ = to_notif.send(ToNotif::Gone { peer: alias(&p.id) }); }
                    }
                }
                Some(ToPhone::Command { peer, msg }) => {
                    if let Some((d, p)) = phones.iter_mut().find(|(_, p)| alias(&p.id) == peer) {
                        let o = p.ancs.command(&msg);
                        pass(o, d, &peer, &bt, &to_notif);
                    }
                }
            },
            e = ev.recv() => match e {
                None => return,
                Some(Event::Phone { device, tag: t }) => {
                    let Some((id, _)) = iphones().into_iter().find(|(id, _)| tag(id) == t) else { continue };
                    phones.insert(device.clone(), Phone { id, ancs: Ancs::default() });
                    if wanted() { if let Some(b) = &bt { let _ = b.send(Cmd::Read { device }); } }
                }
                Some(Event::Reading { device }) => if let Some(p) = phones.get_mut(&device) {
                    p.ancs = Ancs::default();
                    p.ancs.utc_offset_ms = chrono::Local::now().offset().local_minus_utc() as i64 * 1000;
                    let name = iphones().into_iter().find(|(i, _)| *i == p.id).map(|x| x.1).unwrap_or_else(|| "iPhone".into());
                    let peer = alias(&p.id);
                    let _ = to_notif.send(ToNotif::Ready { peer: peer.clone(), name, caps: vec!["notif_source".into(), "call_source".into()] });
                    for msg in Ancs::hello() { let _ = to_notif.send(ToNotif::Message { peer: peer.clone(), msg }); }
                },
                Some(Event::Source { device, data }) => if let Some(p) = phones.get_mut(&device) {
                    let (o, peer) = (p.ancs.source(&data), alias(&p.id));
                    if wanted() { pass(o, &device, &peer, &bt, &to_notif); }
                },
                Some(Event::Data { device, data }) => if let Some(p) = phones.get_mut(&device) {
                    let (o, peer) = (p.ancs.data(&data, chrono::Utc::now().timestamp_millis()), alias(&p.id));
                    pass(o, &device, &peer, &bt, &to_notif);
                },
                Some(Event::Refused { device }) => if let Some(p) = phones.get_mut(&device) {
                    let (o, peer) = (p.ancs.refused(), alias(&p.id));
                    pass(o, &device, &peer, &bt, &to_notif);
                },
                Some(Event::Gone { device }) => if let Some(p) = phones.get(&device) {
                    let _ = to_notif.send(ToNotif::Gone { peer: alias(&p.id) });
                },
            }
        }
    }
}

fn pass(out: Vec<Out>, device: &str, peer: &str, bt: &Option<mpsc::UnboundedSender<Cmd>>, to_notif: &mpsc::UnboundedSender<ToNotif>) {
    for o in out {
        match o {
            Out::Write(data) => if let Some(b) = bt { let _ = b.send(Cmd::Write { device: device.to_string(), data }); },
            Out::Message(msg) => { let _ = to_notif.send(ToNotif::Message { peer: peer.to_string(), msg }); }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tags_match_the_other_platforms() {
        // Same vector as the Mac and iPhone code: SHA-256("airbridge-wake|abc"), first 16 bytes.
        let hex: String = super::tag("abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "fa0943e8eaa230f421ac1f75ebed244e");
    }
}
