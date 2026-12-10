//! A phone's notifications and battery on this computer (§13, §14): one task keeps each phone's list
//! (`features::notif`), shows banners on the desktop (with Open, the notification's buttons and, on KDE, a reply field),
//! answers what the user does with them and with the panel's list, and hands the window what to draw.

use crate::service::Notice;
use features::notif::{self, Change, Phone};
use net::host::Sessions;
use platform::notify::{Banner, Event, Notifier};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum ToNotif {
    Ready { peer: String, name: String, caps: Vec<String> },
    Message { peer: String, msg: Value },
    Gone { peer: String },
    /// From the panel's list.
    Open { peer: String, key: String },
    Dismiss { peer: String, key: String },
    Reply { peer: String, key: String, text: String },
    Action { peer: String, key: String, i: u64 },
}

/// One notification as the window lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub peer: String,
    pub key: String,
    pub device: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub ts: u64,
    /// The app's icon on disk ("" = none yet).
    pub icon: String,
    pub reply: bool,
    pub reply_label: String,
    pub acts: Vec<(u64, String)>,
    pub status: bool,
}

pub fn is_notif(t: &str) -> bool {
    t.starts_with("notif_") || t == "dev_battery"
}

fn icon_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache"))).unwrap_or_else(std::env::temp_dir).join("airbridge/icons")
}

fn icon_path(pkg: &str) -> PathBuf {
    let safe: String = pkg.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_').collect();
    icon_dir().join(format!("{safe}.png"))
}

pub async fn run(sessions: Sessions, notify: Arc<dyn Fn(Notice) + Send + Sync>, mut rx: mpsc::UnboundedReceiver<ToNotif>) {
    let notifier = Notifier::new().await;
    if notifier.is_none() {
        eprintln!("airbridge: no desktop notification service: phone notifications show in the panel only");
    }
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<Event>();
    if let Some(n) = notifier.clone() {
        tokio::spawn(async move {
            if let Some(s) = n.events().await {
                let mut s = std::pin::pin!(s);
                use futures_util::StreamExt;
                while let Some(e) = s.next().await {
                    let _ = ev_tx.send(e);
                }
            }
        });
    }
    let mut phones: HashMap<String, Phone> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    // Banner ids both ways.
    let mut banners: HashMap<(String, String), u32> = HashMap::new();
    let mut by_id: HashMap<u32, (String, String)> = HashMap::new();
    let _ = std::fs::create_dir_all(icon_dir());

    let publish = |phones: &HashMap<String, Phone>, names: &HashMap<String, String>| {
        let mut items = Vec::new();
        for (peer, p) in phones {
            for n in p.sorted() {
                let icon = icon_path(&n.pkg);
                items.push(Item {
                    peer: peer.clone(),
                    key: n.key.clone(),
                    device: names.get(peer).cloned().unwrap_or_default(),
                    app: n.app.clone(),
                    title: if n.title.is_empty() { n.app.clone() } else { n.title.clone() },
                    body: n.body(),
                    ts: n.ts,
                    icon: if icon.exists() { icon.to_string_lossy().into_owned() } else { String::new() },
                    reply: n.reply,
                    reply_label: n.reply_label.clone(),
                    acts: n.acts.clone(),
                    status: n.status(),
                });
            }
        }
        notify(Notice::Notifs(items));
    };

    loop {
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { return };
                match m {
                    ToNotif::Ready { peer, name, caps } => {
                        names.insert(peer.clone(), name);
                        if caps.iter().any(|c| c == "notif_source") {
                            // §13.2: this computer wants notifications (calls come with the call feature).
                            sessions.send(&peer, notif::sub(true, false));
                        }
                    }
                    ToNotif::Message { peer, msg } => {
                        if let Some((pct, charging)) = notif::battery(&msg) {
                            notify(Notice::Battery { id: peer, level: Some((pct, charging)) });
                            continue;
                        }
                        let phone = phones.entry(peer.clone()).or_default();
                        let changes = phone.apply(&msg);
                        if msg.get("t").and_then(|t| t.as_str()) == Some("notif_icon") {
                            if let Some(pkg) = msg.get("pkg").and_then(|p| p.as_str()) {
                                if let Some(png) = phone.icons.get(pkg) {
                                    let _ = std::fs::write(icon_path(pkg), png);
                                }
                            }
                        }
                        for c in changes {
                            match c {
                                Change::Banner(n) => {
                                    let Some(nf) = notifier.as_ref() else { continue };
                                    let mut actions: Vec<(String, String)> = vec![("default".into(), "Open on phone".into())];
                                    actions.extend(n.acts.iter().map(|(i, l)| (format!("a{i}"), l.clone())));
                                    let icon = icon_path(&n.pkg);
                                    let icon = if icon.exists() { icon.to_string_lossy().into_owned() } else { "airbridge".into() };
                                    let title = match &n.conv {
                                        Some(c) => format!("{c} · {}", n.app),
                                        None if n.title.is_empty() => n.app.clone(),
                                        None => n.title.clone(),
                                    };
                                    let id_key = (peer.clone(), n.key.clone());
                                    let replaces = banners.get(&id_key).copied().unwrap_or(0);
                                    let b = Banner { replaces, app: &n.app, icon: &icon, title: &title, body: &n.body(), actions: &actions, reply: n.reply.then_some(n.reply_label.as_str()) };
                                    if let Some(id) = nf.show(&b).await {
                                        banners.insert(id_key.clone(), id);
                                        by_id.insert(id, id_key);
                                    }
                                }
                                Change::Removed(key) => {
                                    if let Some(id) = banners.remove(&(peer.clone(), key)) {
                                        by_id.remove(&id);
                                        if let Some(nf) = notifier.as_ref() {
                                            nf.close(id).await;
                                        }
                                    }
                                }
                                Change::Failed { op, reason } => crate::xfer::desktop_notice("AirBridge", &notif::failure_text(&op, &reason)),
                            }
                        }
                        publish(&phones, &names);
                    }
                    ToNotif::Gone { peer } => {
                        notify(Notice::Battery { id: peer.clone(), level: None });
                        if let Some(mut p) = phones.remove(&peer) {
                            for c in p.apply(&serde_json::json!({"t":"notif_reset"})) {
                                if let Change::Removed(key) = c {
                                    if let (Some(id), Some(nf)) = (banners.remove(&(peer.clone(), key)), notifier.as_ref()) {
                                        by_id.remove(&id);
                                        nf.close(id).await;
                                    }
                                }
                            }
                            publish(&phones, &names);
                        }
                    }
                    ToNotif::Open { peer, key } => {
                        sessions.send(&peer, notif::open(&key));
                    }
                    ToNotif::Dismiss { peer, key } => {
                        sessions.send(&peer, notif::dismiss(&key));
                    }
                    ToNotif::Reply { peer, key, text } => {
                        sessions.send(&peer, notif::reply(&key, &text));
                    }
                    ToNotif::Action { peer, key, i } => {
                        sessions.send(&peer, notif::action(&key, i));
                    }
                }
            }
            e = ev_rx.recv() => {
                let Some(e) = e else { continue };
                match e {
                    Event::Action { id, key } => {
                        let Some((peer, nkey)) = by_id.get(&id).cloned() else { continue };
                        if key == "default" {
                            sessions.send(&peer, notif::open(&nkey));
                        } else if let Some(i) = key.strip_prefix('a').and_then(|i| i.parse().ok()) {
                            sessions.send(&peer, notif::action(&nkey, i));
                        }
                    }
                    Event::Reply { id, text } => {
                        if let Some((peer, nkey)) = by_id.get(&id).cloned() {
                            sessions.send(&peer, notif::reply(&nkey, &text));
                        }
                    }
                    Event::Closed { id, .. } => {
                        if let Some(k) = by_id.remove(&id) {
                            banners.remove(&k);
                        }
                    }
                }
            }
        }
    }
}

/// "now", "5m", "3h", "Mon", "12 Nov": how long ago, the way the Mac's list says it.
pub fn age(ts_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(ts_ms) / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_and_icon_names() {
        assert_eq!(age(1_000, 30_000), "now");
        assert_eq!(age(0, 5 * 60_000), "5m");
        assert_eq!(age(0, 3 * 3_600_000), "3h");
        assert_eq!(age(0, 2 * 86_400_000), "2d");
        assert!(icon_path("com.whats/../app").ends_with("com.whats..app.png"));
        assert!(is_notif("notif_post") && is_notif("dev_battery") && !is_notif("clip"));
    }
}
