//! The background service: store, port, mDNS, pairing link, the host's events, clipboard sync. It reports to the
//! front end (window or terminal) through [`Notice`]s and takes [`Command`]s back.

use net::host::{bind, serve, Event, HostConfig, Sessions};
use net::mdns::Advert;
use net::store::{default_dir, Store};
use protocol::consts::{caps, PLATFORM};
use protocol::link::PairLink;
use protocol::message::msg;
use session::{HostPairing, Identity};
use rand::RngCore;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// What this build always does (§3.1); `ctl_target` is added when input can be injected here.
/// Text clipboard, and showing other devices' screens with this computer's own pointer shaped like theirs (§8.7).
const CAPS: &[&str] = &[caps::CLIP, caps::XFER, caps::MIRROR_SINK, caps::MIRROR_CURSOR, caps::NOTIF_SINK, caps::CALL_SINK, caps::CALL_RING, caps::CALL_RING_PICK, caps::BATTERY_SINK, caps::CLIP_MEDIA, caps::SCREENTIME_SINK];

/// For the front end.
#[derive(Debug, Clone)]
pub enum Notice {
    /// Running: this device's name, the port, the pairing link, and the paired devices `(id, name, plat, clipboard_off)`.
    Started { name: String, port: u16, link: String, paired: Vec<(String, String, String, bool)> },
    /// A device wants to pair: show the digits, answer with [`Command::Decide`].
    Prompt { conn: u64, name: String, plat: String, digits: String },
    PromptDone { conn: u64 },
    Ready { id: String, name: String, plat: String, caps: Vec<String>, clipboard_off: bool },
    Closed { id: String, unpaired: bool },
    Forgotten { id: String },
    /// Per-device clipboard sync toggled.
    ClipboardOff { id: String, off: bool },
    /// Whether `id` can currently be unlocked with this computer's fingerprint (§16).
    UnlockState { id: String, can_unlock: bool },
    /// A file transfer started, moved on, finished or stopped.
    Transfer(crate::xfer::Transfer),
    /// Being controlled by this device now (`None` = not controlled).
    Controlled { by: Option<String> },
    /// This computer's mouse and keyboard are controlling this device now (`None` = back here).
    Controlling { to: Option<String> },
    /// Wayland InputCapture status (`None` = active, `Some` = reason it isn't).
    EdgeStatus(Option<String>),
    /// Every phone notification to list, in order.
    Notifs(Vec<crate::notif::Item>),
    /// Every device's screen time to show (this computer's under the id "").
    ScreenTime(features::screentime::Board),
    /// AirWeb's state for the panel (`None` = not running).
    AirWeb(Option<crate::airweb::View>),
    /// The panel's Pro mirroring setup (`None` = closed).
    #[cfg(target_os = "linux")]
    ProSetup(Option<crate::promirror::SetupView>),
    /// A device offers its screen: open its window.
    MirrorOffer { id: String },
    /// Connect by address didn't work.
    ConnectFailed { text: String },
    /// This computer has a new name.
    Renamed { name: String },
    /// A paired device renamed itself.
    PeerRenamed { id: String, name: String },
    /// The phone's call (`None` = no call).
    Call(Option<crate::notif::CallItem>),
    /// A device's battery and connected Bluetooth accessories (`level: None` and empty accessories = gone with the device).
    Battery { id: String, level: Option<(u8, bool)>, accessories: Vec<features::notif::BatteryAccessory> },
}

/// From the front end.
#[derive(Debug)]
pub enum Command {
    Decide { conn: u64, accept: bool },
    /// Unpair: tell the device if it is connected, then delete its key.
    Forget { id: String },
    /// Choose files and send them to a device.
    SendFiles { peer: String },
    /// Send these files to a device (`--send-to`; the running instance is Linux-only).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    SendPaths { peer: String, paths: Vec<std::path::PathBuf> },
    /// Close the session with a device (it stays paired).
    Disconnect { id: String },
    /// A message to a ready device (the viewer's requests, acks and input).
    Send { peer: String, msg: serde_json::Value },
    /// The layout or the push strength changed in Settings › Displays.
    ControlSettings,
    /// Ask the Wayland InputCapture portal to start again.
    RetryEdge,
    /// AirWeb: start it (or keep it), choose files to add, stop sharing one, a new link, a short link, stop.
    AirWebStart,
    AirWebPick,
    AirWebRemove { id: u64 },
    AirWebNewLink,
    AirWebShort,
    AirWebStop,
    /// The panel's Screen Time opened.
    ScreenTimeLooking,
    /// Rename this computer.
    Rename { name: String },
    /// A switch or the clipboard filters changed in Settings: everyone reads them again.
    SettingsChanged,
    /// Pro mirroring: the setup's steps, use it or not for a phone, forget it.
    #[cfg(target_os = "linux")]
    ProSetup(crate::promirror::Setup),
    #[cfg(target_os = "linux")]
    ProEnable { peer: String, on: bool },
    #[cfg(target_os = "linux")]
    ProForget { peer: String },
    /// Connect to a device by its address ("192.168.1.20" or "host:port").
    Connect { addr: String },
    /// Something done in the panel's notification list.
    Notif(crate::notif::ToNotif),
    /// Turn clipboard sync on or off for one paired device.
    SetClipboardOff { id: String, off: bool },
    /// Request fingerprint unlock for a locked phone (§16).
    Unlock { peer: String },
    /// Mirror window opened or closed for a peer (enables in-place unlock while viewing).
    MirrorViewing { peer: String, name: String, open: bool },
}

/// What to put in the pairing link instead of what this computer sees itself: an address and port other devices
/// can reach (behind port forwarding, a VM's NAT, …). Both optional.
#[derive(Debug, Clone, Default)]
pub struct LinkHint {
    pub addr: Option<String>,
    pub port: Option<u16>,
}

pub async fn run(hint: LinkHint, notify: impl Fn(Notice) + Send + Sync + 'static, mut commands: mpsc::UnboundedReceiver<Command>) -> Result<(), Box<dyn std::error::Error>> {
    let notify: Arc<dyn Fn(Notice) + Send + Sync> = Arc::new(notify);
    let mut store = Store::open(&default_dir())?;
    // Startup sweep: forget paired devices inactive for 30+ days when the setting is enabled.
    if crate::settings::load(&default_dir()).forget_inactive_30d {
        let expired = store.expired_ids(&HashSet::new(), now_secs(), 30);
        for id in expired {
            let _ = store.forget(&id);
        }
    }
    #[cfg(target_os = "linux")]
    crate::promirror::init_clipboard_off(
        store
            .peers()
            .filter(|(_, p)| p.clipboard_off)
            .map(|(id, _)| id.clone())
            .collect(),
    );
    // §8: input injection. On Wayland the desktop asks once (the guide's "Control" step); a saved permission opens silently.
    let injector = match platform::input::Injector::open_quiet().await {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("airbridge: remote control unavailable here: {e}");
            None
        }
    };
    let mut caps: Vec<String> = CAPS.iter().map(|s| s.to_string()).collect();
    if injector.is_some() || platform::input::portal_possible() {
        caps.push(caps::CTL_TARGET.into());
        // §8.8: files dragged across onto this screen arrive as a transfer.
        caps.push("drag_files".into());
    }
    // §13.4: carries a phone's call audio as its Bluetooth hands-free unit (PipeWire).
    if crate::callaudio::available() {
        caps.push("call_audio".into());
    }
    // §15: this computer's own screen time (X11, or what the Wayland desktop tells: see platform::activity).
    if crate::screentime::can_track() {
        caps.push(caps::SCREENTIME_SOURCE.into());
    }
    // §13 as a source: this computer's own notifications (Settings › General).
    #[cfg(target_os = "linux")]
    if crate::deskshare::enabled() {
        caps.push(caps::NOTIF_SOURCE.into());
    }
    // §8.10: "Mirror without asking" granted over Pro mirroring's adb link (when adb is here).
    #[cfg(target_os = "linux")]
    if crate::promirror::adb_path().is_some() {
        caps.push("mirror_trust".into());
    }
    // §8.1: this computer's mouse can cross an edge to another device.
    if crate::control::can_lead() {
        caps.push(caps::CTL_SOURCE.into());
        // §8.6: follows its pointer on from one device to the next, and lets others pass through here.
        caps.push("ctl_pass".into());
        // §8.6 "Any keyboard": X11 lets go of only the keyboard; Wayland lends it together with the pointer or not at all.
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            caps.push("kb_guest".into());
        }
    }
    // §8.7: share this screen with mirror sinks, when it can be grabbed here.
    if crate::mirror::available() {
        caps.push(caps::MIRROR_SOURCE.into());
    }
    // §16: unlock phones with this computer's fingerprint when fprintd has an enrolled finger.
    let fprint_avail = platform::fprint::available().await;
    if fprint_avail {
        caps.push(caps::UNLOCK_SOURCE.into());
    }
    let screen = injector.as_ref().and_then(|i| i.screen()).map(|(w, h)| (w as u32, h as u32));
    let me = Identity {
        id: store.me.id.clone(),
        name: store.me.name.clone(),
        plat: PLATFORM.into(),
        app: env!("CARGO_PKG_VERSION").into(),
        caps,
        screen,
        hw: machine_hw(),
    };
    let paired = store
        .peers()
        .map(|(id, p)| (id.clone(), p.name.clone(), p.plat.clone(), p.clipboard_off))
        .collect();
    let mut secret = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    let (listener, port) = bind().await?;
    let mut advert = Advert::start(&me.id, &me.name, port).map_err(|e| eprintln!("airbridge: mDNS unavailable: {e}")).ok();
    let link = PairLink { id: me.id.clone(), name: me.name.clone(), plat: PLATFORM.into(), addr: hint.addr.clone().or_else(|| net::iface::lan_ipv4().map(|a| a.to_string())), port: Some(hint.port.unwrap_or(port)), secret };
    // Test rigs pair a phone by opening this link on it (QR pairing needs no click here): only when asked for.
    if std::env::var_os("AIRBRIDGE_PRINT_PAIR_LINK").is_some() {
        eprintln!("airbridge: pair link {}", link.to_url());
    }
    notify(Notice::Started { name: me.name.clone(), port, link: link.to_url(), paired });

    let store = Arc::new(Mutex::new(store));
    let me = Arc::new(Mutex::new(me));
    let cfg = HostConfig { me: me.clone(), store: store.clone(), pairing: Arc::new(Mutex::new(HostPairing { qr_secret: Some(secret), confirm: true })) };
    let (tx, mut events) = mpsc::unbounded_channel();
    let sessions = Sessions::default();
    let peer_caps: Arc<Mutex<HashMap<String, Vec<String>>>> = Arc::default();
    let peer_names: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    let peer_plats: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    tokio::spawn(serve(listener, cfg.clone(), tx.clone(), sessions.clone()));
    // Devices reached by address (Connect by address, or another Linux computer that only listens): dialled again while
    // they aren't connected.
    let dialing: Arc<Mutex<std::collections::HashSet<String>>> = Arc::default();
    let dial = {
        let (cfg, tx, sessions, dialing, notify) = (cfg.clone(), tx.clone(), sessions.clone(), dialing.clone(), notify.clone());
        move |host: String, port: u16, by_user: bool| {
            let key = format!("{host}:{port}");
            if !dialing.lock().unwrap().insert(key.clone()) {
                return;
            }
            let (cfg, tx, sessions, dialing, notify) = (cfg.clone(), tx.clone(), sessions.clone(), dialing.clone(), notify.clone());
            tokio::spawn(async move {
                let r = net::host::dial(&host, port, cfg, tx, sessions).await;
                dialing.lock().unwrap().remove(&key);
                if let (Err(e), true) = (r, by_user) {
                    notify(Notice::ConnectFailed { text: tr!("Couldn't connect to {0}: {1}", key, e) });
                }
            });
        }
    };
    {
        let (store, sessions, dial) = (store.clone(), sessions.clone(), dial.clone());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                every.tick().await;
                let live = sessions.connected();
                let want: Vec<String> = store.lock().unwrap().peers().filter(|(id, _)| !live.contains(id)).filter_map(|(_, p)| p.addr.clone()).collect();
                for a in want {
                    if let Some((h, p)) = split_addr(&a) {
                        dial(h, p, false);
                    }
                }
            }
        });
    }
    // §6: files both ways.
    let files = crate::xfer::Hub::new(sessions.clone(), store.clone(), notify.clone());
    let (to_unlock, unlock_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::unlock::run(fprint_avail, sessions.clone(), notify.clone(), unlock_rx));
    let (to_control, control_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::control::run(injector, sessions.clone(), notify.clone(), control_rx, to_control.clone(), files.clone(), to_unlock.clone()));
    let (to_notif, notif_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::notif::run(sessions.clone(), notify.clone(), notif_rx));
    // §17: iPhones over Bluetooth. What the notification code sends to one goes there, not to a session.
    #[cfg(target_os = "linux")]
    let (to_iphone, iphone_rx) = mpsc::unbounded_channel();
    #[cfg(target_os = "linux")]
    {
        let me = store.lock().unwrap().me.id.clone();
        tokio::spawn(crate::iphone::run(me, store.clone(), sessions.clone(), to_notif.clone(), iphone_rx));
        let tx = to_iphone.clone();
        sessions.set_local(Box::new(move |peer, m| peer.ends_with("/bt") && tx.send(crate::iphone::ToPhone::Command { peer: peer.to_string(), msg: m.clone() }).is_ok()));
    }
    #[cfg(target_os = "linux")]
    let (to_pro, pro_rx) = mpsc::unbounded_channel();
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::promirror::run_setup(sessions.clone(), notify.clone(), pro_rx));
    // §13 as a source: this computer's own notifications on the devices that show them.
    #[cfg(target_os = "linux")]
    let (to_desk, desk_rx) = mpsc::unbounded_channel();
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::deskshare::run(sessions.clone(), desk_rx));
    // §14: this computer's battery to the computers that list batteries.
    let (to_bat, bat_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::batteryshare::run(sessions.clone(), bat_rx));
    let (to_st, st_rx) = mpsc::unbounded_channel();
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::preview::serve());
    tokio::spawn(crate::screentime::run(sessions.clone(), notify.clone(), st_rx));
    let (to_mirror, mirror_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::mirror::run(sessions.clone(), to_control.clone(), mirror_rx));

    // §5: local copies go to every ready session that takes clipboard text; §5.1 copied files and images go as a
    // clipboard transfer to the ones that take clipboard media. Peers with `clipboard_off` are skipped.
    let (clip_out, mut clip_rx) = mpsc::unbounded_channel();
    let clip = crate::clip::start(clip_out);
    {
        let sink = clip.clone();
        files.set_clip_sink(Box::new(move |items| sink.media(items)));
    }
    {
        let (sessions, store, peer_caps, peer_names, files) = (sessions.clone(), store.clone(), peer_caps.clone(), peer_names.clone(), files.clone());
        #[cfg(target_os = "linux")]
        let to_iphone = to_iphone.clone();
        tokio::spawn(async move {
            let with = |cap: &str| -> Vec<String> { peer_caps.lock().unwrap().iter().filter(|(_, c)| c.iter().any(|x| x == cap)).map(|(id, _)| id.clone()).collect() };
            while let Some(out) = clip_rx.recv().await {
                match out {
                    crate::clip::Out::Text(m) => {
                        for id in with(caps::CLIP) {
                            if !store.lock().unwrap().is_clipboard_off(&id) {
                                sessions.send(&id, m.clone());
                            }
                        }
                        #[cfg(target_os = "linux")]
                        let _ = to_iphone.send(crate::iphone::ToPhone::Clip(m));
                    }
                    crate::clip::Out::Answer(peer, m) => {
                        if !store.lock().unwrap().is_clipboard_off(&peer) {
                            sessions.send(&peer, m);
                        }
                    }
                    crate::clip::Out::Files(paths) => {
                        for id in with(caps::CLIP_MEDIA) {
                            if !store.lock().unwrap().is_clipboard_off(&id) {
                                let name = peer_names.lock().unwrap().get(&id).cloned().unwrap_or_default();
                                files.send_clip(&id, &name, paths.clone());
                            }
                        }
                    }
                }
            }
        });
    }

    let sweep_inactive = |store: &Arc<Mutex<Store>>, sessions: &Sessions, to_st: &mpsc::UnboundedSender<crate::screentime::ToSt>, notify: &Arc<dyn Fn(Notice) + Send + Sync>| {
        if !crate::settings::load(&default_dir()).forget_inactive_30d {
            return;
        }
        let connected: HashSet<String> = sessions.connected().into_iter().collect();
        let expired = store.lock().unwrap().expired_ids(&connected, now_secs(), 30);
        for id in expired {
            let _ = store.lock().unwrap().forget(&id);
            let _ = to_st.send(crate::screentime::ToSt::Forget { peer: id.clone() });
            notify(Notice::Forgotten { id });
        }
    };
    let mut daily_sweep = tokio::time::interval_at(
        tokio::time::Instant::now() + std::time::Duration::from_secs(86_400),
        std::time::Duration::from_secs(86_400),
    );

    // AirWeb: one session, made when first asked for; the panel hears about every change (coalesced).
    let mut airweb: Option<crate::airweb::Session> = None;
    let mut airweb_short: Option<(String, u64)> = None;
    let (aw_tx, mut aw_rx) = mpsc::unbounded_channel::<()>();
    let aw_view = |s: &Option<crate::airweb::Session>, short: &Option<(String, u64)>| {
        s.as_ref().filter(|s| s.running()).map(|s| {
            let mut v = s.view();
            v.short = short.clone();
            v
        })
    };
    loop {
        tokio::select! {
            _ = daily_sweep.tick() => {
                sweep_inactive(&store, &sessions, &to_st, &notify);
            }
            Some(()) = aw_rx.recv() => {
                while aw_rx.try_recv().is_ok() {}
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                if airweb.as_ref().is_some_and(|s| !s.running()) {
                    airweb = None;
                    airweb_short = None;
                }
                notify(Notice::AirWeb(aw_view(&airweb, &airweb_short)));
            }
            ev = events.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    Event::PairRequest { conn, peer, digits } => notify(Notice::Prompt { conn, name: peer.name, plat: peer.plat, digits }),
                    Event::PairEnded { conn } => notify(Notice::PromptDone { conn }),
                    Event::Ready { peer, .. } => {
                        let clipboard_off = {
                            let mut st = store.lock().unwrap();
                            let _ = st.touch_last_seen(&peer.id, now_secs());
                            st.is_clipboard_off(&peer.id)
                        };
                        #[cfg(target_os = "linux")]
                        crate::promirror::set_clipboard_off(&peer.id, clipboard_off);
                        peer_caps.lock().unwrap().insert(peer.id.clone(), peer.caps.clone());
                        peer_names.lock().unwrap().insert(peer.id.clone(), peer.name.clone());
                        let _ = to_st.send(crate::screentime::ToSt::Ready { peer: peer.id.clone(), caps: peer.caps.clone() });
                        peer_plats.lock().unwrap().insert(peer.id.clone(), peer.plat.clone());
                        #[cfg(target_os = "linux")]
                        crate::promirror::remember_ip(&peer.id, sessions.ip(&peer.id));
                        let _ = to_notif.send(crate::notif::ToNotif::Ready { peer: peer.id.clone(), name: peer.name.clone(), caps: peer.caps.clone() });
                        let _ = to_bat.send(crate::batteryshare::ToBat::Ready { peer: peer.id.clone(), caps: peer.caps.clone() });
                        #[cfg(target_os = "linux")]
                        let _ = to_desk.send(crate::deskshare::ToDesk::Ready { peer: peer.id.clone(), caps: peer.caps.clone() });
                        let _ = to_control.send(crate::control::ToControl::Ready { peer: peer.id.clone(), name: peer.name.clone(), plat: peer.plat.clone(), caps: peer.caps.clone() });
                        #[cfg(target_os = "linux")]
                        let _ = to_iphone.send(crate::iphone::ToPhone::Ready(peer.id.clone()));
                        crate::settings::note_form(&peer.id, peer.form.as_deref());
                        notify(Notice::Ready { id: peer.id, name: peer.name, plat: peer.plat, caps: peer.caps, clipboard_off });
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()) == Some("clip") => {
                        if !store.lock().unwrap().is_clipboard_off(&peer) {
                            clip.received(msg);
                        }
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()) == Some("clip_request") => {
                        if !store.lock().unwrap().is_clipboard_off(&peer) {
                            clip.asked(peer);
                        }
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::unlock::is_unlock) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        let _ = to_unlock.send(crate::unlock::ToUnlock::Message { peer, name, msg });
                    }
                    // §8.7: an iPhone's user started a screen broadcast for this computer; its window opens by itself.
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()) == Some("mirror_offer") => {
                        let sends = peer_caps.lock().unwrap().get(&peer).is_some_and(|c| c.iter().any(|x| x == "mirror_source"));
                        if sends {
                            notify(Notice::MirrorOffer { id: peer });
                        }
                    }
                    // §8.10: the phone asks for "Mirror without asking".
                    #[cfg(target_os = "linux")]
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()) == Some("mirror_trust") => {
                        let (sessions, ip) = (sessions.clone(), sessions.ip(&peer));
                        tokio::spawn(async move {
                            let answer = crate::promirror::mirror_trust(&peer, ip, &msg).await;
                            sessions.send(&peer, answer);
                        });
                    }
                    // §4: a paired device renamed itself.
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()) == Some("name") => {
                        if let Some(name) = msg.get("name").and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty()) {
                            let name: String = name.chars().take(64).collect();
                            let _ = store.lock().unwrap().rename_peer(&peer, &name);
                            peer_names.lock().unwrap().insert(peer.clone(), name.clone());
                            notify(Notice::PeerRenamed { id: peer, name });
                        }
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::screentime::is_st) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        let plat = peer_plats.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        let _ = to_st.send(crate::screentime::ToSt::Message { peer, name, plat, msg });
                    }
                    // Commands from a device showing this computer's notifications (sink → source).
                    #[cfg(target_os = "linux")]
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::deskshare::is_command) => {
                        let _ = to_desk.send(crate::deskshare::ToDesk::Message { peer, msg });
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::notif::is_notif) => {
                        let _ = to_notif.send(crate::notif::ToNotif::Message { peer, msg });
                    }
                    // A device whose screen is shown here: its messages and frames go to its window. A mirror_stop
                    // also reaches this computer's own screen sharing below, when that peer is watching it.
                    Event::Message { peer, msg }
                        if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::viewer::is_view_message)
                            && crate::viewer::message(&peer, &msg)
                            && msg.get("t").and_then(|t| t.as_str()) != Some("mirror_stop") => {}
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::xfer::Hub::is_xfer) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        files.message(&peer, &name, &msg);
                    }
                    Event::Binary { peer, frame } if frame.first() == Some(&features::xfer::KIND_CHUNK) => files.chunk(&peer, &frame),
                    Event::Binary { peer, frame } if frame.first() == Some(&features::mirror::KIND_VIDEO) => {
                        crate::viewer::frame(&peer, frame);
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::mirror::is_mirror) => {
                        // §8.7: only a peer that said it shows screens may start one.
                        let (sink, cursor) = peer_caps.lock().unwrap().get(&peer).map_or((false, false), |c| {
                            (c.iter().any(|x| x == caps::MIRROR_SINK), c.iter().any(|x| x == caps::MIRROR_CURSOR))
                        });
                        if sink {
                            let _ = to_mirror.send(crate::mirror::ToMirror::Message { peer, msg, cursor });
                        }
                    }
                    Event::Message { peer, msg } if msg.get("t").and_then(|t| t.as_str()).is_some_and(crate::control::is_control) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        let _ = to_control.send(crate::control::ToControl::Message { peer, name, msg });
                    }
                    Event::Message { .. } | Event::Binary { .. } => {} // not handled by this build yet
                    Event::Closed { peer, unpaired } => {
                        if !unpaired {
                            let _ = store.lock().unwrap().touch_last_seen(&peer, now_secs());
                        }
                        crate::viewer::gone(&peer);
                        files.gone(&peer);
                        peer_caps.lock().unwrap().remove(&peer);
                        let _ = to_unlock.send(crate::unlock::ToUnlock::Gone { peer: peer.clone() });
                        let _ = to_control.send(crate::control::ToControl::Gone { peer: peer.clone() });
                        let _ = to_mirror.send(crate::mirror::ToMirror::Gone { peer: peer.clone() });
                        let _ = to_notif.send(crate::notif::ToNotif::Gone { peer: peer.clone() });
                        let _ = to_bat.send(crate::batteryshare::ToBat::Gone { peer: peer.clone() });
                        #[cfg(target_os = "linux")]
                        let _ = to_desk.send(crate::deskshare::ToDesk::Gone { peer: peer.clone() });
                        let _ = to_st.send(crate::screentime::ToSt::Gone { peer: peer.clone() });
                        notify(Notice::Closed { id: peer, unpaired });
                    }
                }
            }
            cmd = commands.recv() => {
                match cmd {
                    Some(Command::Decide { conn, accept }) => {
                        sessions.decide(conn, accept);
                        notify(Notice::PromptDone { conn });
                    }
                    Some(Command::Disconnect { id }) => sessions.disconnect(&id),
                    Some(Command::SendPaths { peer, paths }) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        files.send(&peer, &name, paths);
                    }
                    Some(Command::SendFiles { peer }) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_default();
                        let files = files.clone();
                        tokio::spawn(async move {
                            let paths = platform::files::pick(&tr!("Send to {0}", name)).await;
                            if !paths.is_empty() {
                                files.send(&peer, &name, paths);
                            }
                        });
                    }
                    Some(Command::Send { peer, msg }) => {
                        sessions.send(&peer, msg);
                    }
                    #[cfg(target_os = "linux")]
                    Some(Command::ProSetup(s)) => {
                        let s = match s {
                            crate::promirror::Setup::Begin { peer, name, .. } => {
                                let ip = sessions.ip(&peer);
                                crate::promirror::Setup::Begin { peer, name, ip }
                            }
                            other => other,
                        };
                        let _ = to_pro.send(s);
                    }
                    #[cfg(target_os = "linux")]
                    Some(Command::ProEnable { peer, on }) => crate::promirror::set_enabled(&peer, on),
                    #[cfg(target_os = "linux")]
                    Some(Command::ProForget { peer }) => crate::promirror::forget(&peer),
                    Some(Command::Connect { addr }) => match split_addr(&addr) {
                        Some((h, p)) => dial(h, p, true),
                        None => notify(Notice::ConnectFailed { text: tr!("That isn't an address (try 192.168.1.20)").into() }),
                    },
                    Some(Command::Rename { name }) => {
                        let name: String = name.trim().chars().take(64).collect();
                        if !name.is_empty() && store.lock().unwrap().rename(&name).is_ok() {
                            let id = {
                                let mut m = me.lock().unwrap();
                                m.name = name.clone();
                                m.id.clone()
                            };
                            // Seen by name on the network again, and the connected devices hear it now.
                            drop(advert.take());
                            advert = Advert::start(&id, &name, port).ok();
                            for p in sessions.connected() {
                                sessions.send(&p, msg("name").str("name", name.as_str()).build());
                            }
                            notify(Notice::Renamed { name });
                        }
                    }
                    Some(Command::AirWebStart) => {
                        if airweb.is_none() {
                            let tx = aw_tx.clone();
                            let name = me.lock().unwrap().name.clone();
                            airweb = crate::airweb::Session::start(name, move || { let _ = tx.send(()); }).await;
                            if airweb.is_none() {
                                notify(Notice::ConnectFailed { text: tr!("AirWeb couldn't start: ports 47650 to 47659 are all in use").into() });
                            }
                        }
                        let _ = aw_tx.send(());
                    }
                    Some(Command::AirWebPick) => {
                        if let Some(s) = airweb.clone() {
                            tokio::spawn(async move {
                                let paths = platform::files::pick(&tr!("Share with AirWeb")).await;
                                if !paths.is_empty() {
                                    s.add(paths);
                                }
                            });
                        }
                    }
                    Some(Command::AirWebRemove { id }) => {
                        if let Some(s) = airweb.as_ref() {
                            s.remove(id);
                        }
                    }
                    Some(Command::AirWebNewLink) => {
                        if let Some(s) = airweb.as_ref() {
                            airweb_short = None;
                            s.new_link();
                        }
                    }
                    Some(Command::AirWebShort) => {
                        if let Some(s) = airweb.as_ref() {
                            airweb_short = Some(s.short());
                            let _ = aw_tx.send(());
                        }
                    }
                    Some(Command::AirWebStop) => {
                        if let Some(s) = airweb.take() {
                            s.stop();
                        }
                        airweb_short = None;
                        notify(Notice::AirWeb(None));
                    }
                    Some(Command::SettingsChanged) => {
                        clip.reload();
                        let _ = to_notif.send(crate::notif::ToNotif::Settings);
                        #[cfg(target_os = "linux")]
                        let _ = to_iphone.send(crate::iphone::ToPhone::Refresh);
                        #[cfg(target_os = "linux")]
                        let _ = to_desk.send(crate::deskshare::ToDesk::Settings);
                        let _ = to_st.send(crate::screentime::ToSt::Settings);
                        let _ = to_control.send(crate::control::ToControl::Settings);
                        let _ = to_unlock.send(crate::unlock::ToUnlock::Settings);
                        sweep_inactive(&store, &sessions, &to_st, &notify);
                    }
                    Some(Command::SetClipboardOff { id, off }) => {
                        let _ = store.lock().unwrap().set_clipboard_off(&id, off);
                        #[cfg(target_os = "linux")]
                        crate::promirror::set_clipboard_off(&id, off);
                        notify(Notice::ClipboardOff { id, off });
                    }
                    Some(Command::Unlock { peer }) => {
                        let name = peer_names.lock().unwrap().get(&peer).cloned().unwrap_or_else(|| "The phone".into());
                        let _ = to_unlock.send(crate::unlock::ToUnlock::Request { peer, name });
                    }
                    Some(Command::MirrorViewing { peer, name, open }) => {
                        let _ = to_unlock.send(crate::unlock::ToUnlock::MirrorOpen { peer, name, open });
                    }
                    Some(Command::ScreenTimeLooking) => {
                        let _ = to_st.send(crate::screentime::ToSt::Looking);
                    }
                    Some(Command::Notif(n)) => {
                        let _ = to_notif.send(n);
                    }
                    Some(Command::ControlSettings) => {
                        let _ = to_control.send(crate::control::ToControl::Settings);
                    }
                    Some(Command::RetryEdge) => {
                        let _ = to_control.send(crate::control::ToControl::RetryPortal);
                    }
                    Some(Command::Forget { id }) => {
                        // §3.5: tell it first if it is connected, then forget locally.
                        sessions.send(&id, msg("unpair").build());
                        sessions.disconnect(&id);
                        let _ = store.lock().unwrap().forget(&id);
                        let _ = to_st.send(crate::screentime::ToSt::Forget { peer: id.clone() });
                        notify(Notice::Forgotten { id });
                    }
                    None => {}
                }
            }
        }
    }
    Ok(())
}

/// "192.168.1.20", "host:47633", "[fe80::1]:47632" → (host, port); the default port when there is none.
pub fn split_addr(a: &str) -> Option<(String, u16)> {
    let a = a.trim().trim_start_matches("ws://").trim_end_matches('/');
    if a.is_empty() || a.contains(char::is_whitespace) {
        return None;
    }
    if let Some(rest) = a.strip_prefix('[') {
        let (h, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => protocol::consts::PORT_FIRST,
            None => return None,
        };
        return Some((h.to_string(), port));
    }
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_string(), p.parse().ok()?)),
        Some(_) => Some((a.to_string(), protocol::consts::PORT_FIRST)), // a bare IPv6 address
        None => Some((a.to_string(), protocol::consts::PORT_FIRST)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(split_addr(" 192.168.1.20 "), Some(("192.168.1.20".into(), 47632)));
        assert_eq!(split_addr("pc.local:47633"), Some(("pc.local".into(), 47633)));
        assert_eq!(split_addr("[fe80::1]:47640"), Some(("fe80::1".into(), 47640)));
        assert_eq!(split_addr("fe80::1"), Some(("fe80::1".into(), 47632)));
        assert_eq!(split_addr("a b"), None);
        assert_eq!(split_addr("host:port"), None);
    }
}

/// Current Unix epoch seconds.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `hello.hw` (§3.1): a hash of this computer's machine id, never the id itself. AirBridge's own id is new on every
/// install; this stays, so the other devices replace the old entry when AirBridge is installed again.
fn machine_hw() -> Option<String> {
    use sha2::{Digest, Sha256};
    let raw = ["/etc/machine-id", "/var/lib/dbus/machine-id"].iter().find_map(|p| std::fs::read_to_string(p).ok())?;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let d = Sha256::digest(format!("airbridge-hw|{raw}").as_bytes());
    Some(d.iter().take(16).map(|b| format!("{b:02x}")).collect())
}
