//! §13.4 Talk on this computer: answering a call here (or picking this computer for its audio) makes this computer the
//! phone's Bluetooth hands-free unit, and the call plays on its speakers and microphone (platform::btcall). The link
//! is dropped when the call ends, so calls answered on the phone stay on the phone.

use features::call;
use net::host::Sessions;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;

pub enum Cmd {
    /// `call_audio_state` from the phone.
    State { peer: String, bt: Option<bool>, name: Option<String>, headset: Option<String> },
    /// Answer button here: link first (when allowed), then the answer.
    Answer { peer: String, call: String, phone: String },
    /// A call's state changed (`ringing`, `active`, `held`, `ended`).
    Call { peer: String, state: String },
    Gone { peer: String },
}

#[derive(Default, Clone)]
struct Bt {
    on: Option<bool>,
    name: Option<String>,
    headset: Option<String>,
}

/// Can this computer carry calls at all (PipeWire's tools present; BlueZ is asked when a call needs it).
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        platform::btcall::tools_present()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn talk_here() -> bool {
    crate::settings::load(&net::store::default_dir()).talk_here
}

/// Pure (tests): why the call can't come here, or None to try.
/// This computer's name, which is also its Bluetooth name on most desktops (`call_audio_hello`).
pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn blocker(bt_on: Option<bool>, headset: Option<&str>, phone: &str) -> Option<String> {
    if bt_on == Some(false) {
        return Some(format!("Bluetooth is off on {phone}."));
    }
    headset.filter(|h| !h.is_empty()).map(|h| format!("{phone} is using {h}."))
}

pub fn spawn(sessions: Sessions) -> mpsc::UnboundedSender<Cmd> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
    tokio::spawn(async move {
        let mut phones: HashMap<String, Bt> = HashMap::new();
        #[cfg(target_os = "linux")]
        let mut linked: Option<(String, platform::btcall::Phone)> = None;
        #[cfg(target_os = "linux")]
        let mut bridge: Option<platform::btcall::Bridge> = None;
        let mut waiting_audio = 0u32;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                c = rx.recv() => {
                    let Some(c) = c else { return };
                    match c {
                        Cmd::State { peer, bt, name, headset } => { phones.insert(peer, Bt { on: bt, name, headset }); }
                        Cmd::Answer { peer, call: id, phone } => {
                            let bt = phones.get(&peer).cloned().unwrap_or_default();
                            if available() && talk_here() {
                                if let Some(why) = blocker(bt.on, bt.headset.as_deref(), &phone) {
                                    crate::xfer::desktop_notice("AirBridge", &why);
                                } else {
                                    #[cfg(target_os = "linux")]
                                    {
                                        let want = bt.name.clone().unwrap_or_else(|| phone.clone());
                                        match platform::btcall::find(&want).await {
                                            Ok(p) => match platform::btcall::connect(&p).await {
                                                Ok(()) => { linked = Some((peer.clone(), p)); waiting_audio = 20; }
                                                Err(e) => crate::xfer::desktop_notice("AirBridge", &e),
                                            },
                                            Err(e) => crate::xfer::desktop_notice("AirBridge", &e),
                                        }
                                    }
                                }
                            }
                            sessions.send(&peer, call::action(&id, "answer"));
                        }
                        Cmd::Call { peer, state } => {
                            #[cfg(target_os = "linux")]
                            if linked.as_ref().is_some_and(|(p, _)| *p == peer) {
                                if state == "ended" {
                                    bridge = None;
                                    if let Some((_, p)) = linked.take() { platform::btcall::disconnect(&p).await; }
                                    waiting_audio = 0;
                                } else if state == "active" && bridge.is_none() {
                                    waiting_audio = waiting_audio.max(20);
                                }
                            }
                            let _ = (&peer, &state);
                        }
                        Cmd::Gone { peer } => {
                            phones.remove(&peer);
                            #[cfg(target_os = "linux")]
                            if linked.as_ref().is_some_and(|(p, _)| *p == peer) {
                                bridge = None;
                                if let Some((_, p)) = linked.take() { platform::btcall::disconnect(&p).await; }
                            }
                        }
                    }
                }
                // The voice link comes up a moment after the answer: look for its nodes for up to 20 s.
                _ = tick.tick(), if waiting_audio > 0 => {
                    waiting_audio -= 1;
                    #[cfg(target_os = "linux")]
                    if let Some((_, p)) = linked.as_ref() {
                        let addr = p.address.clone();
                        let (src, sink) = tokio::task::spawn_blocking(move || platform::btcall::nodes(&addr)).await.unwrap_or((None, None));
                        if let (Some(src), Some(sink)) = (src, sink) {
                            bridge = Some(platform::btcall::Bridge::start(&src, &sink));
                            waiting_audio = 0;
                        }
                    }
                }
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blockers() {
        assert_eq!(blocker(Some(false), None, "Pixel").as_deref(), Some("Bluetooth is off on Pixel."));
        assert_eq!(blocker(Some(true), Some("Galaxy Buds2"), "Pixel").as_deref(), Some("Pixel is using Galaxy Buds2."));
        assert_eq!(blocker(None, Some(""), "Pixel"), None);
        assert_eq!(blocker(Some(true), None, "Pixel"), None);
    }
}
