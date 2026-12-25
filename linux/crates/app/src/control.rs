//! Remote control (§8), both ways, in one task so the two never chain (§8.6): being controlled (the input injector and
//! `features::control`, input injected in order without blocking the network) and controlling another device through a
//! screen edge (`platform::pointer` and `features::edge`).

use crate::service::Notice;
use features::control::{Do, Input, Target};
use features::edge::{Controller, Layout, Out};
use std::collections::{HashMap, HashSet};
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
    /// Ask the Wayland InputCapture portal to try starting again.
    RetryPortal,
    /// Active single-monitor mirror bounds `(x, y, w, h)` for `peer`, or `None` when mirroring stops.
    MirrorBounds { peer: String, bounds: Option<(f64, f64, f64, f64)> },
}

/// When a hand was last at a pointer or keyboard between this device and another one, either way (milliseconds since the start).
static HAND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn uptime() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 10_000
}

fn note(msg: &Value) {
    if msg.get("t").and_then(|t| t.as_str()).is_some_and(|t| t.starts_with("ptr_") || t == "key" || t == "ctl_enter") {
        HAND.store(uptime(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Files give way to it (§6.1): within the last second and a half.
pub fn busy() -> bool {
    uptime().saturating_sub(HAND.load(std::sync::atomic::Ordering::Relaxed)) < 1500
}

/// Message types that belong to remote control.
pub fn is_control(t: &str) -> bool {
    matches!(t, "ctl_enter" | "ctl_leave" | "ctl_ack" | "ctl_busy" | "ctl_side" | "kb_here" | "ptr_move" | "ptr_abs" | "ptr_scroll" | "ptr_btn" | "ptr_click" | "key" | "action" | "drag_carry" | "drag_drop" | "drag_cancel")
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

fn has(caps: &HashMap<String, Vec<String>>, id: &str, cap: &str) -> bool {
    caps.get(id).is_some_and(|c| c.iter().any(|x| x == cap))
}

/// What a pointer passing through this computer can go on to.
fn look_around(target: &mut Target, lead: &Controller, caps: &HashMap<String, Vec<String>>) {
    let with = |cap: &str| caps.keys().filter(|id| has(caps, id, cap)).cloned().collect::<HashSet<_>>();
    target.around.layout = lead.layout.clone();
    target.around.online = with(protocol::consts::caps::CTL_TARGET);
    target.around.passes = with("ctl_pass");
    target.around.guests = with("kb_guest");
    target.around.push = lead.threshold;
}

/// A phone has no arrangement of its own: it is told where this computer sits around it (§8.6, `ctl_map`).
fn tell_phones(lead: &Controller, caps: &HashMap<String, Vec<String>>, sessions: &Sessions) {
    for id in caps.keys().filter(|id| has(caps, id, "ctl_map")) {
        let m = match lead.layout.map.get(id).and_then(|p| p.edge.map(|e| (p, e))) {
            Some((p, e)) => serde_json::json!({"t":"ctl_map","edge":e.opposite().wire(),"start":p.start,"end":p.end}),
            None => serde_json::json!({"t":"ctl_map"}),
        };
        sessions.send(id, m);
    }
}

/// The user put devices somewhere else: the computers among them are told, so both arrangements agree (§8.1, `ctl_side`).
fn tell_computers(old: &Layout, lead: &Controller, caps: &HashMap<String, Vec<String>>, sessions: &Sessions) {
    for (id, p) in &lead.layout.map {
        let same = old.map.get(id).is_some_and(|o| o.edge == p.edge && (o.start - p.start).abs() < 0.001 && (o.end - p.end).abs() < 0.001);
        let Some(e) = p.edge.filter(|_| !same && has(caps, id, "ctl_pass")) else { continue };
        let mut m = serde_json::json!({"t":"ctl_side","edge":e.opposite().wire()});
        // A shared edge is this computer's own business: over there it keeps the part it has.
        if lead.layout.all_on(e).len() == 1 {
            m["start"] = p.start.into();
            m["end"] = p.end.into();
        }
        sessions.send(id, m);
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
                note(&msg);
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
            Out::Keyboard { to } => {
                if let Some(w) = watch {
                    w.keyboard(to.is_some());
                }
                if let Some(name) = to {
                    crate::xfer::desktop_notice("AirBridge", &tr!("Typing on {0}. Move this PC's mouse to type here.", name));
                }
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
    to_unlock: mpsc::UnboundedSender<crate::unlock::ToUnlock>,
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
    let mut need_alt = crate::settings::load(&net::store::default_dir()).alt_cross;
    let mut caps_of: HashMap<String, Vec<String>> = HashMap::new();
    let mut names_of: HashMap<String, String> = HashMap::new();
    let mut prev_capturing: Option<String> = None;
    let notify_cross = |lead: &Controller, prev: &mut Option<String>, names: &HashMap<String, String>, to_unlock: &mpsc::UnboundedSender<crate::unlock::ToUnlock>| {
        let cur = lead.capturing().map(str::to_string);
        if cur != *prev {
            *prev = cur.clone();
            match cur {
                Some(peer) => {
                    let name = names.get(&peer).cloned().unwrap_or_else(|| "The phone".into());
                    let _ = to_unlock.send(crate::unlock::ToUnlock::Crossed { peer, name });
                }
                None => {
                    let _ = to_unlock.send(crate::unlock::ToUnlock::Left);
                }
            }
        }
    };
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
                        Ev::Motion { x, y, dx, dy, button, alt } => lead.motion(x, y, if need_alt && !alt { 0.0 } else { dx }, if need_alt && !alt { 0.0 } else { dy }, button, t),
                        Ev::Moved { dx, dy } => lead.moved(dx, dy, t),
                        Ev::Button { b, down } => lead.button(b, down),
                        Ev::Scroll { dx, dy, px } => lead.scroll(dx, dy, px),
                        Ev::Key { code, down } => lead.key(code, down, t),
                        Ev::Click => lead.clicked(),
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
                        Ev::PortalStatus(status) => {
                            notify(Notice::EdgeStatus(status));
                            vec![]
                        }
                    };
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    notify_cross(&lead, &mut prev_capturing, &names_of, &to_unlock);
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
                    names_of.insert(peer.clone(), name);
                    caps_of.insert(peer, caps);
                    look_around(&mut target, &lead, &caps_of);
                    tell_phones(&lead, &caps_of, &sessions);
                    continue;
                }
                Some(ToControl::MirrorBounds { peer, bounds }) => {
                    target.set_mirror_bounds(&peer, bounds);
                    continue;
                }
                Some(ToControl::Settings) => {
                    let old = lead.layout.clone();
                    load_controller(&mut lead);
                    need_alt = crate::settings::load(&net::store::default_dir()).alt_cross;
                    share_edges(&lead, watch.as_ref());
                    look_around(&mut target, &lead, &caps_of);
                    tell_phones(&lead, &caps_of, &sessions);
                    tell_computers(&old, &lead, &caps_of, &sessions);
                    continue;
                }
                Some(ToControl::RetryPortal) => {
                    if let Some(w) = watch.as_ref() {
                        share_edges(&lead, Some(w));
                        w.retry_portal();
                    }
                    continue;
                }
                Some(ToControl::Message { peer, name, msg }) if msg.get("t").and_then(|t| t.as_str()) == Some("ctl_side") => {
                    // §8.1: the user moved this computer in the other one's arrangement; keep ours the other way round.
                    let Some(edge) = msg.get("edge").and_then(|e| e.as_str()).and_then(features::control::Edge::parse) else { continue };
                    let at = |k: &str, d: f64| msg.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
                    if msg.get("start").is_none() && lead.layout.map.get(&peer).is_some_and(|p| p.edge == Some(edge)) {
                        continue;
                    }
                    lead.layout.set(&peer, Some(edge), at("start", 0.25), at("end", 0.75), &name);
                    save_layout(&lead.layout);
                    share_edges(&lead, watch.as_ref());
                    look_around(&mut target, &lead, &caps_of);
                    tell_phones(&lead, &caps_of, &sessions);
                    continue;
                }
                // §8.6: the pointer that went through here is on that device now: this keyboard types there.
                Some(ToControl::Message { peer, msg, .. }) if msg.get("t").and_then(|t| t.as_str()) == Some("kb_here") => {
                    let outs = lead.keyboard_here(&peer, msg.get("on").and_then(|v| v.as_bool()) == Some(true), msg.get("for").and_then(|v| v.as_str()).unwrap_or(""));
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    continue;
                }
                // The device this mouse is controlling answers (ack, busy, sends the cursor back).
                Some(ToControl::Message { peer, msg, .. })
                    if lead.capturing() == Some(peer.as_str()) && matches!(msg.get("t").and_then(|t| t.as_str()), Some("ctl_ack" | "ctl_leave" | "ctl_busy")) =>
                {
                    let outs = lead.on_message(&peer, &msg, now());
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    notify_cross(&lead, &mut prev_capturing, &names_of, &to_unlock);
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
                    note(&msg);
                    target.on_message(&peer, &name, &msg, now())
                }
                Some(ToControl::Gone { peer }) => {
                    let was = lead.is_online(&peer);
                    let outs = lead.peer_gone(&peer);
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    notify_cross(&lead, &mut prev_capturing, &names_of, &to_unlock);
                    if was {
                        share_edges(&lead, watch.as_ref());
                    }
                    caps_of.remove(&peer);
                    names_of.remove(&peer);
                    look_around(&mut target, &lead, &caps_of);
                    target.peer_gone(&peer)
                }
            },
            _ = tick.tick() => {
                let outs = lead.tick(now());
                carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                notify_cross(&lead, &mut prev_capturing, &names_of, &to_unlock);
                if slow.elapsed() < Duration::from_millis(100) {
                    continue;
                }
                slow = Instant::now();
                // Control allowed while running (the guide's step): start injecting without a restart.
                if injector.is_none() && platform::input::portal_allowed() && last_try.elapsed() > Duration::from_secs(2) {
                    last_try = Instant::now();
                    if let Ok(i) = Injector::open_quiet().await {
                        target = Target::new(i.screen());
                        look_around(&mut target, &lead, &caps_of);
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
                Do::Glow(e, level) => {
                    if let Some(g) = glow.as_ref() {
                        let (w, h) = lead.screen;
                        g.show(side(e), 0.0, if e.vertical() { h } else { w }, level)
                    }
                }
                Do::Dropped { what, from } => crate::xfer::desktop_notice(&tr!("Receiving {0}", what), &tr!("From {0}", from)),
                Do::Status(s) => {
                    // §8.6: a computer being controlled never controls onward.
                    let outs = lead.set_controlled(s.is_some());
                    carry_out(outs, watch.as_ref(), glow.as_ref(), &sessions, &notify, &files);
                    notify_cross(&lead, &mut prev_capturing, &names_of, &to_unlock);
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
