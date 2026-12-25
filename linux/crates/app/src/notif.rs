//! A phone's notifications, calls and battery on this computer (§13, §14): one task keeps each phone's list
//! (`features::notif`), shows banners on the desktop (with Open, the notification's buttons and, on KDE, a reply field),
//! answers what the user does with them and with the panel's list, and hands the window what to draw.

use crate::service::Notice;
use features::call::{self, Call};
use features::notif::{self, Change, Phone};
use features::ring::{Mode, Presence, Ring};
use net::host::Sessions;
use platform::notify::{Banner, Event, Notifier};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    /// A call button in the panel: answer, decline, end, mute, unmute, speaker_on, speaker_off.
    Call { peer: String, id: String, op: String },
    /// The Phone switches changed in Settings.
    Settings,
}

/// The phone's call, as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallItem {
    pub peer: String,
    pub device: String,
    pub call: Call,
    /// The caller's photo on disk ("" = none).
    pub photo: String,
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
    t.starts_with("notif_") || t == "dev_battery" || matches!(t, "call_state" | "call_photo" | "call_result" | "call_presence" | "call_ring_pick" | "call_audio_state")
}

/// How long since the last key or mouse input here, read once a second off the async runtime (§13.5).
#[derive(Clone)]
struct IdleWatch(Arc<Mutex<Option<(u64, Instant)>>>);

impl IdleWatch {
    fn start() -> IdleWatch {
        let w = IdleWatch(Arc::new(Mutex::new(None)));
        let slot = w.0.clone();
        let _ = std::thread::Builder::new().name("input-idle".into()).spawn(move || {
            let Some(idle) = platform::activity::Idle::open() else { return };
            loop {
                *slot.lock().unwrap() = idle.ms().map(|ms| (ms, Instant::now()));
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        w
    }

    /// Ms since the last input, now (None: not known here).
    fn ms(&self) -> Option<u64> {
        self.0.lock().unwrap().map(|(ms, at)| ms + at.elapsed().as_millis() as u64)
    }
}

/// A call ringing on this computer: where it rings (`features::ring`) and the ring itself.
struct RingCall {
    ring: Ring,
    sound: Option<crate::ringer::Ringing>,
}

#[allow(clippy::too_many_arguments)]
fn check_ring(peer: &str, r: &mut RingCall, mode: Mode, input: Option<u64>, phone: Option<&Presence>, now: u64, source_has_ring: bool, sessions: &Sessions) {
    let step = r.ring.check(mode, input, phone, now, source_has_ring);
    for m in step.send {
        sessions.send(peer, m);
    }
    if step.start {
        r.sound = crate::ringer::Ringing::start();
    }
    if step.stop {
        r.sound = None;
    }
}

fn photo_path(peer: &str, id: &str) -> PathBuf {
    let safe = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>();
    icon_dir().join(format!("call-{}-{}.jpg", safe(peer), safe(id)))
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
    // The current call of each phone, and its banner.
    let mut calls: HashMap<String, Call> = HashMap::new();
    let mut call_banners: HashMap<u32, (String, String)> = HashMap::new();
    let _ = std::fs::create_dir_all(icon_dir());
    // Settings › Phone: notifications, calls, sounds; the phones that send them.
    let load = || {
        let st = crate::settings::load(&net::store::default_dir());
        (st.phone_notifs, st.phone_calls, st.phone_sounds, Mode::from_index(st.call_ring))
    };
    let (mut want_notifs, mut want_calls, mut sounds, mut ring_mode) = load();
    let audio = crate::callaudio::spawn(sessions.clone()); // §13.4
    let mut sources: Vec<String> = Vec::new();
    // §13.5 where a call rings: each phone's ringing call here, what the phone says about its user, and what it supports
    // (call_ring, call_ring_pick).
    let t0 = Instant::now();
    let now_ms = move || t0.elapsed().as_millis() as u64;
    let idle = IdleWatch::start();
    let mut rings: HashMap<String, RingCall> = HashMap::new();
    let mut presence: HashMap<String, Presence> = HashMap::new();
    let mut ring_caps: HashMap<String, (bool, bool)> = HashMap::new();
    let mut computers: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut ring_tick = tokio::time::interval(Duration::from_secs(1));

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
                        // A computer sharing its own notifications (it can lead the pointer: ctl_source) rather than a phone.
                        if caps.iter().any(|c| c == "ctl_source") {
                            computers.insert(peer.clone());
                        } else {
                            computers.remove(&peer);
                        }
                        ring_caps.insert(peer.clone(), (caps.iter().any(|c| c == "call_ring"), caps.iter().any(|c| c == "call_ring_pick")));
                        if caps.iter().any(|c| c == "call_audio_info") && crate::callaudio::available() {
                            sessions.send(&peer, serde_json::json!({"t": "call_audio_hello", "bt_name": crate::callaudio::hostname()}));
                        }
                        if caps.iter().any(|c| c == "notif_source" || c == "call_source") {
                            // §13.2: what this computer wants (Settings › Phone).
                            sources.retain(|p| *p != peer);
                            sources.push(peer.clone());
                            sessions.send(&peer, notif::sub(want_notifs, want_calls));
                        }
                    }
                    ToNotif::Message { peer, msg } => {
                        if msg.get("t").and_then(|t| t.as_str()) == Some("dev_battery") {
                            let level = msg.get("pct").and_then(|_| notif::battery(&msg));
                            let accessories = notif::battery_accessories(&msg);
                            notify(Notice::Battery { id: peer, level, accessories });
                            continue;
                        }
                        match msg.get("t").and_then(|t| t.as_str()) {
                            Some("call_presence") => {
                                if let Some(p) = Presence::parse(&msg, now_ms()) {
                                    presence.insert(peer.clone(), p);
                                    if let Some(r) = rings.get_mut(&peer) {
                                        let has = ring_caps.get(&peer).is_some_and(|c| c.0);
                                        check_ring(&peer, r, ring_mode, idle.ms(), presence.get(&peer), now_ms(), has, &sessions);
                                    }
                                }
                                continue;
                            }
                            Some("call_ring_pick") => {
                                if let Some(r) = rings.get_mut(&peer) {
                                    if r.ring.pick(&msg) {
                                        let has = ring_caps.get(&peer).is_some_and(|c| c.0);
                                        check_ring(&peer, r, ring_mode, idle.ms(), presence.get(&peer), now_ms(), has, &sessions);
                                    }
                                }
                                continue;
                            }
                            Some("call_photo") => {
                                use base64::Engine;
                                if let (Some(id), Some(jpg)) = (msg.get("id").and_then(|v| v.as_str()), msg.get("jpg").and_then(|v| v.as_str()).and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())) {
                                    let _ = std::fs::write(photo_path(&peer, id), jpg);
                                }
                                continue;
                            }
                            Some("call_result") => {
                                if let Some(text) = call::failure(&msg) {
                                    crate::xfer::desktop_notice("AirBridge", &text);
                                }
                                continue;
                            }
                            Some("call_audio_state") => {
                                let st = |k: &str| msg.get(k).and_then(|v| v.as_str()).map(str::to_string);
                                let _ = audio.send(crate::callaudio::Cmd::State { peer: peer.clone(), bt: msg.get("bt").and_then(|v| v.as_bool()), name: st("bt_name"), headset: st("headset") });
                                continue;
                            }
                            Some("call_state") => {
                                let Some(c) = Call::parse(&msg).filter(|_| want_calls) else { continue };
                                let _ = audio.send(crate::callaudio::Cmd::Call { peer: peer.clone(), state: c.state.clone() });
                                let device = names.get(&peer).cloned().unwrap_or_default();
                                let photo = photo_path(&peer, &c.id);
                                let photo = if photo.exists() { photo.to_string_lossy().into_owned() } else { String::new() };
                                // The banner rings while it rings, and goes once answered or over.
                                let banner = call_banners.iter().find(|(_, (p, id))| *p == peer && *id == c.id).map(|(b, _)| *b);
                                if c.state == "ringing" {
                                    if let (None, Some(nf)) = (banner, notifier.as_ref()) {
                                        let mut actions = Vec::new();
                                        if c.can("answer") {
                                            actions.push(("answer".to_string(), tr!("Answer").to_string()));
                                        }
                                        if c.can("decline") {
                                            actions.push(("decline".to_string(), tr!("Decline").to_string()));
                                        }
                                        let body = [c.detail(), tr!("Calling on {0}", device)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                                        let icon = if photo.is_empty() { "call-start".to_string() } else { photo.clone() };
                                        let title = c.caller();
                                        // The ring is this computer's own (crate::ringer), when it rings at all; the banner only rings
                                        // where nothing here can play the sound.
                                        let b = Banner { replaces: 0, app: "Phone", icon: &icon, title: &title, body: &body, actions: &actions, reply: None, call: true, quiet: !sounds || crate::ringer::available() };
                                        if let Some(id) = nf.show(&b).await {
                                            call_banners.insert(id, (peer.clone(), c.id.clone()));
                                        }
                                    }
                                } else if let Some(b) = banner {
                                    call_banners.remove(&b);
                                    if let Some(nf) = notifier.as_ref() {
                                        nf.close(b).await;
                                    }
                                }
                                // Where it rings: decided when it starts ringing, checked again every second until it stops.
                                if c.state == "ringing" {
                                    if !rings.get(&peer).is_some_and(|r| r.ring.id == c.id) {
                                        let (has, pick) = ring_caps.get(&peer).copied().unwrap_or((false, false));
                                        let mut r = RingCall { ring: Ring::new(&c.id, now_ms(), pick), sound: None };
                                        check_ring(&peer, &mut r, ring_mode, idle.ms(), presence.get(&peer), now_ms(), has, &sessions);
                                        rings.insert(peer.clone(), r);
                                    }
                                } else if rings.get(&peer).is_some_and(|r| r.ring.id == c.id) {
                                    rings.remove(&peer);
                                }
                                if c.state == "ended" {
                                    calls.remove(&peer);
                                    let _ = std::fs::remove_file(photo_path(&peer, &c.id));
                                } else {
                                    calls.insert(peer.clone(), c);
                                }
                                let shown = calls.iter().next().map(|(p, c)| {
                                    let ph = photo_path(p, &c.id);
                                    CallItem { peer: p.clone(), device: names.get(p).cloned().unwrap_or_default(), call: c.clone(), photo: if ph.exists() { ph.to_string_lossy().into_owned() } else { String::new() } }
                                });
                                notify(Notice::Call(shown));
                                continue;
                            }
                            _ => {}
                        }
                        if !want_notifs && msg.get("t").and_then(|t| t.as_str()).is_some_and(|t| t.starts_with("notif_") && t != "notif_state") {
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
                                    let open = if computers.contains(&peer) { tr!("Open on {0}", names.get(&peer).map_or("that computer", |n| n.as_str())) } else { tr!("Open on phone").into() };
                                    let mut actions: Vec<(String, String)> = vec![("default".into(), open)];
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
                                    let b = Banner { replaces, app: &n.app, icon: &icon, title: &title, body: &n.body(), actions: &actions, reply: n.reply.then_some(n.reply_label.as_str()), call: false, quiet: !sounds };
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
                        let _ = audio.send(crate::callaudio::Cmd::Gone { peer: peer.clone() });
                        sources.retain(|p| *p != peer);
                        rings.remove(&peer);
                        presence.remove(&peer);
                        ring_caps.remove(&peer);
                        notify(Notice::Battery { id: peer.clone(), level: None, accessories: Vec::new() });
                        if calls.remove(&peer).is_some() {
                            notify(Notice::Call(None));
                        }
                        let gone: Vec<u32> = call_banners.iter().filter(|(_, (p, _))| *p == peer).map(|(b, _)| *b).collect();
                        for b in gone {
                            call_banners.remove(&b);
                            if let Some(nf) = notifier.as_ref() {
                                nf.close(b).await;
                            }
                        }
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
                    ToNotif::Settings => {
                        let (n, c, snd, mode) = load();
                        sounds = snd;
                        ring_mode = mode;
                        if (n, c) != (want_notifs, want_calls) {
                            for p in &sources {
                                sessions.send(p, notif::sub(n, c));
                            }
                        }
                        if want_notifs && !n {
                            // Off: everything from the phones goes, banners too.
                            for (peer, mut p) in phones.drain() {
                                for ch in p.apply(&serde_json::json!({"t":"notif_reset"})) {
                                    if let (Change::Removed(key), Some(nf)) = (ch, notifier.as_ref()) {
                                        if let Some(id) = banners.remove(&(peer.clone(), key)) {
                                            by_id.remove(&id);
                                            nf.close(id).await;
                                        }
                                    }
                                }
                            }
                            publish(&phones, &names);
                        }
                        if want_calls && !c {
                            calls.clear();
                            rings.clear();
                            for (b, _) in call_banners.drain() {
                                if let Some(nf) = notifier.as_ref() {
                                    nf.close(b).await;
                                }
                            }
                            notify(Notice::Call(None));
                        }
                        (want_notifs, want_calls) = (n, c);
                    }
                    ToNotif::Call { peer, id, op } if op == "answer" => {
                        let phone = names.get(&peer).cloned().unwrap_or_else(|| "your phone".into());
                        let _ = audio.send(crate::callaudio::Cmd::Answer { peer, call: id, phone });
                    }
                    ToNotif::Call { peer, id, op } => {
                        sessions.send(&peer, call::action(&id, &op));
                    }
                    ToNotif::Action { peer, key, i } => {
                        sessions.send(&peer, notif::action(&key, i));
                    }
                }
            }
            _ = ring_tick.tick(), if !rings.is_empty() => {
                let now = now_ms();
                let input = idle.ms();
                for (peer, r) in rings.iter_mut() {
                    let has = ring_caps.get(peer).is_some_and(|c| c.0);
                    check_ring(peer, r, ring_mode, input, presence.get(peer), now, has, &sessions);
                }
            }
            e = ev_rx.recv() => {
                let Some(e) = e else { continue };
                match e {
                    Event::Action { id, key } if call_banners.contains_key(&id) => {
                        let (peer, call_id) = call_banners[&id].clone();
                        if key == "answer" {
                            let phone = names.get(&peer).cloned().unwrap_or_else(|| "your phone".into());
                            let _ = audio.send(crate::callaudio::Cmd::Answer { peer, call: call_id, phone });
                        } else if key == "decline" {
                            sessions.send(&peer, call::action(&call_id, &key));
                        }
                    }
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
                    Event::Closed { id, .. } if call_banners.contains_key(&id) => {
                        call_banners.remove(&id);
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
