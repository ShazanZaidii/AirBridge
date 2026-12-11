//! This computer's own notifications on your other devices (§13 as a source, like a phone and the Windows app): what
//! the desktop shows (platform::notify_watch) goes to every connected device that shows notifications (`notif_sink`),
//! as a list that can be cleared from there, and GNOME apps' notifications opened.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use features::desknotif::{self, Change, Desk, List};
use net::host::Sessions;
use platform::notify_watch::{self, DeskEvent, Open};
use serde_json::{json, Value};
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum ToDesk {
    Ready { peer: String, caps: Vec<String> },
    Gone { peer: String },
    /// A command from a device showing ours (`notif_sub`, `notif_dismiss`, `notif_open`, …).
    Message { peer: String, msg: Value },
    Settings,
}

/// Commands a device showing this computer's notifications sends (sink → source).
pub fn is_command(t: &str) -> bool {
    matches!(t, "notif_sub" | "notif_dismiss" | "notif_open" | "notif_reply" | "notif_action")
}

/// Settings › General: share this computer's notifications.
pub fn enabled() -> bool {
    crate::settings::load(&net::store::default_dir()).share_notifs
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn icon_message(pkg: &str, icon: &str, entry: &str) -> Option<Value> {
    use base64::Engine;
    let png = notify_watch::icon_png(icon, entry)?;
    Some(json!({"t": "notif_icon", "pkg": pkg, "png": base64::engine::general_purpose::STANDARD.encode(png)}))
}

/// AIRBRIDGE_DEBUG_DESK=1: say what goes where (for tests).
fn debug(what: &str) {
    if std::env::var_os("AIRBRIDGE_DEBUG_DESK").is_some() {
        eprintln!("airbridge: desk notifications: {what}");
    }
}

pub async fn run(sessions: Sessions, mut rx: mpsc::UnboundedReceiver<ToDesk>) {
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<DeskEvent>();
    tokio::spawn(async move {
        if !notify_watch::watch(ev_tx).await {
            eprintln!("airbridge: this session's bus doesn't allow watching notifications; this computer's notifications stay here");
        }
    });
    let mut on = enabled();
    let mut list = List::default();
    // Per key: how it opens, and its icon source (name or path, .desktop id).
    let mut opens: HashMap<String, Box<Open>> = HashMap::new();
    let mut icons: HashMap<String, (String, String)> = HashMap::new();
    let mut sinks: HashSet<String> = HashSet::new();
    let mut unsubscribed: HashSet<String> = HashSet::new();
    let mut icons_sent: HashMap<String, HashSet<String>> = HashMap::new();
    let mut expire = tokio::time::interval(Duration::from_secs(600));

    let send_icon = |peer: &str, d: &Desk, icons: &HashMap<String, (String, String)>, sent: &mut HashMap<String, HashSet<String>>| {
        if !sent.entry(peer.to_string()).or_default().insert(d.pkg.clone()) {
            return;
        }
        if let Some((icon, entry)) = icons.get(&d.key) {
            if let Some(m) = icon_message(&d.pkg, icon, entry) {
                sessions.send(peer, m);
            }
        }
    };
    let resync = |peer: &str, list: &List, icons: &HashMap<String, (String, String)>, sent: &mut HashMap<String, HashSet<String>>| {
        sessions.send(peer, desknotif::state(true));
        sessions.send(peer, desknotif::reset());
        for d in list.items().iter().rev() {
            send_icon(peer, d, icons, sent);
            sessions.send(peer, desknotif::post(d, false));
        }
        sessions.send(peer, list.order());
    };

    loop {
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { return };
                match m {
                    ToDesk::Ready { peer, caps } => {
                        if caps.iter().any(|c| c == "notif_sink") {
                            sinks.insert(peer.clone());
                            if on {
                                resync(&peer, &list, &icons, &mut icons_sent);
                            }
                        }
                    }
                    ToDesk::Gone { peer } => {
                        sinks.remove(&peer);
                        unsubscribed.remove(&peer);
                        icons_sent.remove(&peer);
                    }
                    ToDesk::Settings => {
                        let now = enabled();
                        if now != on {
                            on = now;
                            for p in &sinks {
                                if on {
                                    icons_sent.remove(p);
                                    resync(p, &list, &icons, &mut icons_sent);
                                } else {
                                    sessions.send(p, desknotif::state(false));
                                    sessions.send(p, desknotif::reset());
                                }
                            }
                        }
                    }
                    ToDesk::Message { peer, msg } => {
                        let t = msg.get("t").and_then(|t| t.as_str()).unwrap_or_default();
                        let key = msg.get("key").and_then(|k| k.as_str()).unwrap_or_default().to_string();
                        match t {
                            "notif_sub" => {
                                debug(&format!("{peer} subscribed: {msg}"));
                                if msg.get("notifs").and_then(Value::as_bool) == Some(false) {
                                    unsubscribed.insert(peer);
                                } else {
                                    unsubscribed.remove(&peer);
                                }
                            }
                            "notif_dismiss" => {
                                let ok = if let Some(id) = key.strip_prefix('f').and_then(|i| i.parse::<u32>().ok()) {
                                    // The server answers with NotificationClosed, which takes it off every device.
                                    notify_watch::close(id).await
                                } else if list.remove(&key).is_some() {
                                    // GNOME keeps a GNotification in its own list; here it goes from the others.
                                    for p in &sinks {
                                        sessions.send(p, desknotif::remove(&key));
                                    }
                                    true
                                } else {
                                    false
                                };
                                sessions.send(&peer, desknotif::result(&key, "dismiss", ok, Some("failed")));
                            }
                            "notif_open" => {
                                let ok = match opens.get(&key) {
                                    Some(o) => notify_watch::open(o).await,
                                    None => false,
                                };
                                sessions.send(&peer, desknotif::result(&key, "open", ok, Some("failed")));
                            }
                            "notif_reply" => {
                                sessions.send(&peer, desknotif::result(&key, "reply", false, Some("no_reply")));
                            }
                            "notif_action" => {
                                sessions.send(&peer, desknotif::result(&key, "action", false, Some("no_action")));
                            }
                            _ => {}
                        }
                    }
                }
            }
            e = ev_rx.recv() => {
                let Some(e) = e else { continue };
                let changes = match e {
                    DeskEvent::Posted { key, app, entry, icon, title, body, open } => {
                        let app = desknotif::app_name(&app, &entry);
                        let pkg = if entry.is_empty() { app.to_lowercase() } else { entry.clone() };
                        let body = desknotif::plain(&body);
                        let title = desknotif::plain(&title);
                        let (title, body) = if title.is_empty() { (app.clone(), body) } else { (title, body) };
                        if let Some(o) = open {
                            opens.insert(key.clone(), o);
                        }
                        icons.insert(key.clone(), (icon, entry));
                        let openable = opens.contains_key(&key);
                        list.post(Desk { key, pkg, app, title, body, ts: now_ms(), openable })
                    }
                    DeskEvent::Closed { key } => list.remove(&key).into_iter().collect(),
                };
                if !on || changes.is_empty() {
                    continue;
                }
                for c in changes {
                    for p in sinks.iter().filter(|p| !unsubscribed.contains(*p)) {
                        match &c {
                            Change::Posted(d, alert) => {
                                debug(&format!("posted {} \"{}\" to {p}", d.key, d.title));
                                send_icon(p, d, &icons, &mut icons_sent);
                                sessions.send(p, desknotif::post(d, *alert));
                            }
                            Change::Removed(k) => {
                                sessions.send(p, desknotif::remove(k));
                            }
                        }
                    }
                    if let Change::Removed(k) = &c {
                        opens.remove(k);
                        icons.remove(k);
                    }
                }
                for p in sinks.iter().filter(|p| !unsubscribed.contains(*p)) {
                    sessions.send(p, list.order());
                }
            }
            _ = expire.tick() => {
                for c in list.expire(now_ms()) {
                    if let Change::Removed(k) = c {
                        opens.remove(&k);
                        icons.remove(&k);
                        if on {
                            for p in &sinks {
                                sessions.send(p, desknotif::remove(&k));
                            }
                        }
                    }
                }
            }
        }
    }
}
