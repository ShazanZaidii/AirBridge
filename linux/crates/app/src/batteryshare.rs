//! Tells computers that list batteries (`battery_sink`: the Mac's Batteries widget, the Windows list) how full this
//! computer's battery is (`dev_battery`, §14), like the Windows app does. Nothing is sent from a computer without one.
//! Checked every 30 s and sent only when the percentage or charging changed, plus once when such a device connects.

use std::collections::HashSet;
use std::time::Duration;

use net::host::Sessions;
use serde_json::json;
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum ToBat {
    Ready { peer: String, caps: Vec<String> },
    Gone { peer: String },
}

fn message((pct, charging): (u8, bool)) -> serde_json::Value {
    json!({"t": "dev_battery", "pct": pct, "charging": charging})
}

pub async fn run(sessions: Sessions, mut rx: mpsc::UnboundedReceiver<ToBat>) {
    let mut sinks: HashSet<String> = HashSet::new();
    let mut last = platform::power::battery();
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                None => return,
                Some(ToBat::Ready { peer, caps }) => {
                    if caps.iter().any(|c| c == "battery_sink") {
                        if let Some(b) = platform::power::battery() {
                            sessions.send(&peer, message(b));
                        }
                        sinks.insert(peer);
                    }
                }
                Some(ToBat::Gone { peer }) => {
                    sinks.remove(&peer);
                }
            },
            _ = tick.tick() => {
                let now = platform::power::battery();
                if now != last {
                    last = now;
                    if let Some(b) = now {
                        for p in &sinks {
                            sessions.send(p, message(b));
                        }
                    }
                }
            }
        }
    }
}
