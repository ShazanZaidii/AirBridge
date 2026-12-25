//! Unlocking a phone with this computer's fingerprint over `fprintd` (protocol.md §16).
//! Wires the pure [`features::unlock::UnlockDecision`] state machine to `platform::fprint`,
//! edge crossing, mirror windows, and the device menu.

use crate::service::Notice;
use features::unlock::{UnlockDecision, UnlockOutcome, REQUEST_TIMEOUT_MS};
use net::host::Sessions;
use platform::fprint::VerifyOutcome;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToUnlock {
    Message { peer: String, name: String, msg: Value },
    Gone { peer: String },
    /// The cursor just crossed onto `peer` through a screen edge.
    Crossed { peer: String, name: String },
    /// The cursor came back to this computer.
    Left,
    /// A mirror window opened or closed for `peer`.
    MirrorOpen { peer: String, name: String, open: bool },
    /// Manual unlock request (device menu or mirror window Unlock button).
    Request { peer: String, name: String },
    /// Settings changed (re-read `unlock_on_cross`).
    Settings,
}

enum Internal {
    Verified { peer: String, name: String, outcome: VerifyOutcome },
    Timeout { peer: String, name: String, req_id: String },
}

pub fn is_unlock(t: &str) -> bool {
    matches!(t, "unlock_state" | "unlock_result")
}

static AVAILABLE: AtomicBool = AtomicBool::new(false);
static CAN_UNLOCK: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Whether this computer has an enrolled fingerprint available via `fprintd`.
pub fn available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

/// Whether `peer` can currently be unlocked with a fingerprint.
pub fn can_unlock(peer: &str) -> bool {
    CAN_UNLOCK
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.contains(peer))
}

fn set_can_unlock_cache(peer: &str, can: bool) {
    let mut g = CAN_UNLOCK.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if can {
        set.insert(peer.to_string());
    } else {
        set.remove(peer);
    }
}

pub async fn run(
    fprint_available: bool,
    sessions: Sessions,
    notify: Arc<dyn Fn(Notice) + Send + Sync>,
    mut rx: mpsc::UnboundedReceiver<ToUnlock>,
) {
    AVAILABLE.store(fprint_available, Ordering::Relaxed);
    let mut decision = UnlockDecision::new();
    let mut controlling: Option<String> = None;
    let mut viewing: HashSet<String> = HashSet::new();
    let mut unlock_on_cross = crate::settings::load(&net::store::default_dir()).unlock_on_cross;
    let (int_tx, mut int_rx) = mpsc::unbounded_channel::<Internal>();
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;

    let report = |peer: &str, name: &str, outcome: &UnlockOutcome| {
        if let Some(text) = outcome.text(name) {
            crate::xfer::desktop_notice("AirBridge", &text);
            crate::viewer::flash_hint(peer, &text);
        }
    };

    let launch_verify = |decision: &mut UnlockDecision, peer: &str, name: &str, int_tx: &mpsc::UnboundedSender<Internal>| {
        match decision.begin_unlock(peer) {
            Ok(()) => {
                crate::viewer::flash_hint(peer, &tr!("Touch the fingerprint sensor to unlock {0}", name));
                let (peer, name, tx) = (peer.to_string(), name.to_string(), int_tx.clone());
                tokio::spawn(async move {
                    let outcome = platform::fprint::verify_fingerprint().await;
                    let _ = tx.send(Internal::Verified { peer, name, outcome });
                });
            }
            Err(Some(err)) => report(peer, name, &err),
            Err(None) => {}
        }
    };

    let sync_ui = |peer: &str, can: bool, notify: &Arc<dyn Fn(Notice) + Send + Sync>| {
        set_can_unlock_cache(peer, can);
        crate::viewer::set_can_unlock(peer, can);
        notify(Notice::UnlockState { id: peer.to_string(), can_unlock: can });
    };

    loop {
        tokio::select! {
            msg = rx.recv() => {
                let Some(msg) = msg else { return };
                match msg {
                    ToUnlock::Message { peer, name, msg } => match msg.get("t").and_then(|t| t.as_str()) {
                        Some("unlock_state") => {
                            if let Some((old, new)) = decision.on_unlock_state(&peer, &msg) {
                                let can = decision.can_unlock(&peer, fprint_available);
                                sync_ui(&peer, can, &notify);
                                let active = controlling.as_deref() == Some(peer.as_str()) || viewing.contains(&peer);
                                if decision.should_offer_in_place(&peer, old.as_ref(), &new, active, fprint_available, unlock_on_cross, now()) {
                                    launch_verify(&mut decision, &peer, &name, &int_tx);
                                }
                            }
                        }
                        Some("unlock_result") => {
                            if let Some(outcome) = decision.on_unlock_result(&peer, &msg, now()) {
                                report(&peer, &name, &outcome);
                            }
                        }
                        _ => {}
                    },
                    ToUnlock::Crossed { peer, name } => {
                        controlling = Some(peer.clone());
                        if decision.should_offer_on_cross(&peer, fprint_available, unlock_on_cross, now()) {
                            launch_verify(&mut decision, &peer, &name, &int_tx);
                        }
                    }
                    ToUnlock::Left => {
                        controlling = None;
                    }
                    ToUnlock::MirrorOpen { peer, name, open } => {
                        if open {
                            viewing.insert(peer.clone());
                            if decision.should_offer_on_cross(&peer, fprint_available, unlock_on_cross, now()) {
                                launch_verify(&mut decision, &peer, &name, &int_tx);
                            }
                        } else {
                            viewing.remove(&peer);
                        }
                    }
                    ToUnlock::Request { peer, name } => {
                        if !fprint_available {
                            report(&peer, &name, &UnlockOutcome::BiometricFailed("Set up a fingerprint on this computer to use this.".into()));
                            continue;
                        }
                        launch_verify(&mut decision, &peer, &name, &int_tx);
                    }
                    ToUnlock::Gone { peer } => {
                        decision.on_peer_disconnected(&peer);
                        viewing.remove(&peer);
                        if controlling.as_deref() == Some(peer.as_str()) {
                            controlling = None;
                        }
                        sync_ui(&peer, false, &notify);
                    }
                    ToUnlock::Settings => {
                        unlock_on_cross = crate::settings::load(&net::store::default_dir()).unlock_on_cross;
                    }
                }
            }
            ev = int_rx.recv() => {
                let Some(ev) = ev else { return };
                match ev {
                    Internal::Verified { peer, name, outcome } => {
                        match outcome {
                            VerifyOutcome::Matched => {
                                let req_id = uuid::Uuid::new_v4().to_string();
                                let msg = decision.register_request(&peer, &req_id);
                                if !sessions.send(&peer, msg) {
                                    let out = UnlockOutcome::Failed("the phone is offline".into());
                                    decision.complete_before_send(&peer, &out, now());
                                    report(&peer, &name, &out);
                                } else {
                                    let (peer, name, req_id, tx) = (peer, name, req_id, int_tx.clone());
                                    tokio::spawn(async move {
                                        tokio::time::sleep(Duration::from_millis(REQUEST_TIMEOUT_MS)).await;
                                        let _ = tx.send(Internal::Timeout { peer, name, req_id });
                                    });
                                }
                            }
                            VerifyOutcome::NoMatch(why) => {
                                let out = UnlockOutcome::BiometricFailed(why);
                                decision.complete_before_send(&peer, &out, now());
                                report(&peer, &name, &out);
                            }
                            VerifyOutcome::Cancelled => {
                                decision.complete_before_send(&peer, &UnlockOutcome::Cancelled, now());
                            }
                            VerifyOutcome::Unavailable(why) => {
                                let out = UnlockOutcome::BiometricFailed(why);
                                decision.complete_before_send(&peer, &out, now());
                                report(&peer, &name, &out);
                            }
                        }
                    }
                    Internal::Timeout { peer, name, req_id } => {
                        if let Some(outcome) = decision.on_timeout(&peer, &req_id) {
                            report(&peer, &name, &outcome);
                        }
                    }
                }
            }
        }
    }
}
