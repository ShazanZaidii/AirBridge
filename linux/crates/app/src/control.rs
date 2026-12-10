//! Remote control (§8), both ways, in one task so the two never chain (§8.6): being controlled (the input injector and
//! `features::control`, input injected in order without blocking the network) and controlling another device through a
//! screen edge (`platform::pointer` and `features::edge`).

use crate::service::Notice;
use features::control::{Do, Input, Target};
use features::edge::{Controller, Layout, Out};
use platform::edges::Side;
use platform::glow::Glow;
use platform::pointer::{EdgeWatch, Ev};
use net::host::Sessions;
use platform::input::Injector;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub enum ToControl {
    Message { peer: String, name: String, msg: Value },
    Gone { peer: String },
    /// A device is ready; one that takes input (`ctl_target`) can sit on an edge.
    Ready { peer: String, name: String, plat: String, caps: Vec<String> },
    /// This computer's own mouse and keyboard (`platform::pointer`).
    Pointer(Ev),
    /// The layout or the push strength changed in the window: read the settings again.
    Settings,
}

/// Message types that belong to remote control.
pub fn is_control(t: &str) -> bool {
    matches!(t, "ctl_enter" | "ctl_leave" | "ctl_ack" | "ctl_busy" | "ptr_move" | "ptr_abs" | "ptr_scroll" | "ptr_btn" | "ptr_click" | "key" | "action" | "drag_carry" | "drag_drop" | "drag_cancel")
}

/// This computer's mouse can cross an edge to another device: X11, or the InputCapture portal on Wayland.
pub fn can_lead() -> bool {
    std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn side(e: features::control::Edge) -> Side {
    use features::control::Edge;
    match e {
        Edge::Left => Side::Left,
        Edge::Right => Side::Right,
        Edge::Top => Side::Top,
        Edge::Bottom => Side::Bottom,
    }
}

/// Tell the watcher where devices that are online sit (Wayland catches the pointer only there).
fn share_edges(lead: &Controller, watch: Option<&EdgeWatch>) {
    if let Some(w) = watch {
        w.set_edges(lead.live_edges().into_iter().map(|(e, a, b)| (side(e), a, b)).collect());
    }
}

fn load_controller(c: &mut Controller) {
    let s = crate::settings::load(&net::store::default_dir());
    c.layout = Layout::from_json(&s.layout);
    c.threshold = s.push.clamp(30, 300) as f64;
    c.home_shortcuts = s.home_shortcuts;
}

fn save_layout(l: &Layout) {
    let dir = net::store::default_dir();
    let mut s = crate::settings::load(&dir);
    s.layout = l.to_json();
    crate::settings::save(&dir, &s);
}

/// What the edge controller wants done.
fn carry_out(outs: Vec<Out>, watch: Option<&EdgeWatch>, glow: Option<&Glow>, sessions: &Sessions, notify: &Arc<dyn Fn(Notice) + Send + Sync>, files: &crate::xfer::Hub) {
    for o in outs {
        match o {
            Out::Send { peer, msg } => {
                sessions.send(&peer, msg);
            }
            Out::Grab => {
                if let Some(w) = watch {
                    w.grab()
                }
            }
            Out::Hide => {}
            Out::Strip(at) => {
                if let Some(w) = watch {
                    w.strip(at.map(|(e, a, b)| (side(e), a, b)))
                }
            }
            Out::Carry => {
                if let Some(w) = watch {
                    w.carry()
                }
            }
            Out::SendFiles { peer, name, paths } => files.send(&peer, &name, paths.into_iter().map(std::path::PathBuf::from).collect()),
            Out::Release { x, y } => {
                if let Some(w) = watch {
                    w.release(x, y)
                }
            }
            Out::Status(to) => {
                eprintln!("airbridge: {}", to.as_deref().map(|n| format!("controlling {n}")).unwrap_or_else(|| "back on this computer".into()));
                notify(Notice::Controlling { to })
            }
            Out::Notice(text) => crate::xfer::desktop_notice("AirBridge", &text),
            Out::Glow { edge, from, to, level } => {
                if let Some(g) = glow {
                    g.show(side(edge), from, to, level)
                }
            }
        }
    }
}

/// Runs until the channel closes. Without an injector, control requests are answered "unavailable".
pub async fn run(
    mut injector: Option<Injector>,
    sessions: Sessions,
    notify: Arc<dyn Fn(Notice) + Send + Sync>,
    mut rx: mpsc::UnboundedReceiver<ToControl>,
    me: mpsc::UnboundedSender<ToControl>,
    files: crate::xfer::Hub,
) {
    let mut target = Target::new(injector.as_ref().and_then(|i| i.screen()));
    // Controlling through an edge: the watcher feeds this task; without it (Wayland) nothing ever crosses.
    let watch = if can_lead() {
        EdgeWatch::start(move |e| {
            let _ = me.send(ToControl::Pointer(e));
        })
        .map_err(|e| eprintln!("airbridge: no edge crossing here: {e}"))
        .ok()
    } else {
        None
    };
    let mut lead = Controller::new(Layout::default(), watch.as_ref().map_or((0.0, 0.0), |w| w.screen));
    load_controller(&mut lead);
    // The glow on an edge while a push charges (none on GNOME Wayland, which has no overlays for apps).
    let glow = watch.as_ref().and_then(|w| Glow::start(w.screen));
    let desktop = platform::desktop::Desktop::detect();
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    // Often while controlling (moves are coalesced to ~120 a second), rarely otherwise.
    let mut tick = tokio::time::interval(Duration::from_millis(8));
    let mut slow = Instant::now();
    let mut last_try = Instant::now();
    loop {
        let todo = tokio::select! {
            m = rx.recv() => match m {
                None => return,
                Some(ToControl::Pointer(e)) => {
                    let t = now();
                    let outs = match e {
                        Ev::Motion { x, y, dx, dy, button } => lead.motion(x, y, dx, dy, button, t),
                        Ev::Moved { dx, dy } => lead.moved(dx, dy, t),
                        Ev::Button { b, down } => lead.button(b, down),
                        Ev::Scroll { dx, dy, px } => lead.scroll(dx, dy, px),
                        Ev::Key { code, down } => lead.key(code, down, t),
                        Ev::Lost => lead.recall(),
                        Ev::DragFiles(f) => {
                            lead.drag_files(f.into_iter().map(|x| features::edge::CarryFile { path: x.path, name: x.name, kind: x.kind, size: x.size }).collect());
                            vec![]
                        }
                        Ev::Dropped(paths) => lead.dropped(paths),
                        Ev::Screen { w, h } => {
                            lead.screen = (w, h);
                            if let Some(g) = glow.as_ref() {
                                g.resize(w, h);
                            }
                            vec![]
                        }
                    };
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    continue;
                }
                Some(ToControl::Ready { peer, name, plat, caps }) => {
                    if watch.is_some() && caps.iter().any(|c| c == protocol::consts::caps::CTL_TARGET) {
                        lead.peer_takes_drops(&peer, caps.iter().any(|c| c == "drag_files") && caps.iter().any(|c| c == protocol::consts::caps::XFER));
                        if lead.peer_ready(&peer, &name, &plat) {
                            save_layout(&lead.layout);
                        }
                        share_edges(&lead, watch.as_ref());
                    }
                    continue;
                }
                Some(ToControl::Settings) => {
                    load_controller(&mut lead);
                    share_edges(&lead, watch.as_ref());
                    continue;
                }
                // The device this mouse is controlling answers (ack, busy, sends the cursor back).
                Some(ToControl::Message { peer, msg, .. })
                    if lead.capturing() == Some(peer.as_str()) && matches!(msg.get("t").and_then(|t| t.as_str()), Some("ctl_ack" | "ctl_leave" | "ctl_busy")) =>
                {
                    let outs = lead.on_message(&peer, &msg, now());
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    continue;
                }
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
                Some(ToControl::Gone { peer }) => {
                    let was = lead.is_online(&peer);
                    let outs = lead.peer_gone(&peer);
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    if was {
                        share_edges(&lead, watch.as_ref());
                    }
                    target.peer_gone(&peer)
                }
            },
            _ = tick.tick() => {
                let outs = lead.tick(now());
                carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                if slow.elapsed() < Duration::from_millis(100) {
                    continue;
                }
                slow = Instant::now();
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
                Do::Ghost(g) => crate::ghost::show(g),
                Do::Dropped { what, from } => crate::xfer::desktop_notice(&format!("Receiving {what}"), &format!("From {from}")),
                Do::Status(s) => {
                    // §8.6: a computer being controlled never controls onward.
                    let outs = lead.set_controlled(s.is_some());
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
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
