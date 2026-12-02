//! Being controlled (§8): one task owns the input injector and the control model (`features::control`), so input is
//! injected in order and never blocks the network.

use crate::service::Notice;
use features::control::{Do, Input, Target};
use net::host::Sessions;
use platform::input::Injector;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToControl {
    Message { peer: String, name: String, msg: Value },
    Gone { peer: String },
}

/// Message types that belong to remote control.
pub fn is_control(t: &str) -> bool {
    matches!(t, "ctl_enter" | "ctl_leave" | "ptr_move" | "ptr_abs" | "ptr_scroll" | "ptr_btn" | "ptr_click" | "key" | "action")
}

/// Runs until the channel closes. Without an injector, control requests are answered "unavailable".
pub async fn run(mut injector: Option<Injector>, sessions: Sessions, notify: Arc<dyn Fn(Notice) + Send + Sync>, mut rx: mpsc::UnboundedReceiver<ToControl>) {
    let mut target = Target::new(injector.as_ref().and_then(|i| i.screen()));
    let desktop = platform::desktop::Desktop::detect();
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_try = Instant::now();
    loop {
        let todo = tokio::select! {
            m = rx.recv() => match m {
                None => return,
                Some(ToControl::Message { peer, name, msg }) => {
                    // Everything but the stream of moves goes to the log: enough to see what a controller sends.
                    if let Some(t) = msg.get("t").and_then(|t| t.as_str()).filter(|t| !matches!(*t, "ptr_move" | "ptr_abs" | "ptr_scroll")) {
                        eprintln!("airbridge: control from {name}: {t}");
                    }
                    if injector.is_none() {
                        if msg.get("t").and_then(|t| t.as_str()) == Some("ctl_enter") {
                            sessions.send(&peer, serde_json::json!({"t":"ctl_leave","reason":"unavailable"}));
                        }
                        continue;
                    }
                    target.on_message(&peer, &name, &msg, now())
                }
                Some(ToControl::Gone { peer }) => target.peer_gone(&peer),
            },
            _ = tick.tick() => {
                // Control allowed while running (the guide's step): start injecting without a restart.
                if injector.is_none() && platform::input::portal_allowed() && last_try.elapsed() > Duration::from_secs(2) {
                    last_try = Instant::now();
                    if let Ok(i) = Injector::open_quiet().await {
                        target = Target::new(i.screen());
                        injector = Some(i);
                    }
                }
                target.tick(now())
            }
        };
        for d in todo {
            match d {
                Do::Send { peer, msg } => {
                    if msg.get("t").and_then(|t| t.as_str()) == Some("ctl_busy") {
                        eprintln!("airbridge: busy, told {peer}: {msg}");
                    }
                    sessions.send(&peer, msg);
                }
                Do::Status(s) => {
                    eprintln!("airbridge: {}", s.as_deref().map(|n| format!("controlled by {n}")).unwrap_or_else(|| "control released".into()));
                    notify(Notice::Controlled { by: s })
                }
                Do::Action(name) => {
                    // What the shortcut means on this desktop: its own keys or its own tool.
                    match platform::desktop::action(desktop, &name, &platform::desktop::installed) {
                        Some(platform::desktop::Act::Run(cmd)) => {
                            platform::desktop::spawn(&cmd);
                        }
                        Some(platform::desktop::Act::Keys(keys)) => {
                            if let Some(inj) = injector.as_mut() {
                                for &k in &keys {
                                    inj.key(k, true).await;
                                }
                                for &k in keys.iter().rev() {
                                    inj.key(k, false).await;
                                }
                            }
                        }
                        None => eprintln!("airbridge: no {name} on this desktop"),
                    }
                }
                Do::Inject(i) => {
                    let Some(inj) = injector.as_mut() else { continue };
                    match i {
                        Input::Pause { ms } => tokio::time::sleep(Duration::from_millis(ms)).await,
                        Input::Move { dx, dy } => inj.move_rel(dx, dy).await,
                        Input::Warp { x, y } => inj.warp(x, y).await,
                        Input::Button { code, down } => inj.button(code, down).await,
                        Input::Scroll { dx, dy, px } => inj.scroll(dx, dy, px).await,
                        Input::Key { code, down } => inj.key(code, down).await,
                    }
                }
            }
        }
    }
}
