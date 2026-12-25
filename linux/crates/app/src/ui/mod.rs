//! The window: runs the service on a background runtime and draws [`AppState`] in the Slint window
//! (ui/main.slint). Notices arrive on the runtime and are applied on the UI thread.

mod guide;
mod qr;

use crate::service::{self, Command, Notice};
use crate::state::{plat_label, AppState};
use features::edge::{Edge, EdgeAlign, Layout};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

slint::include_modules!();

pub fn run(addr: service::LinkHint, background: bool, show: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    crate::words::choose(&crate::settings::load(&net::store::default_dir()).language);
    let window = MainWindow::new()?;
    crate::words!(window);
    // Its windows carry the app's id (Wayland app_id, X11 WM_CLASS), so docks show AirBridge's icon and this
    // computer's screen time counts it like any app; set before any window is shown.
    let _ = slint::set_xdg_app_id("airbridge");
    // Settings › General › Desktop widgets.
    #[cfg(target_os = "linux")]
    if crate::settings::load(&net::store::default_dir()).desktop_widgets {
        crate::widgets::set_shown(true);
    }
    let state = Arc::new(Mutex::new(AppState::default()));
    // Debug builds only: AIRBRIDGE_DEMO_GHOST=1 shows a carried drag's ghost by the pointer.
    #[cfg(all(debug_assertions, target_os = "linux"))]
    if std::env::var_os("AIRBRIDGE_DEMO_GHOST").is_some() {
        crate::ghost::show(Some(features::control::Ghost { label: "2 items".into(), kind: "image".into(), count: 2 }));
    }
    // Debug builds only: AIRBRIDGE_DEMO_PRO=1 opens the Pro mirroring setup at the pairing code.
    #[cfg(all(debug_assertions, target_os = "linux"))]
    if std::env::var_os("AIRBRIDGE_DEMO_PRO").is_some() {
        state.lock().unwrap().pro_setup = Some(crate::promirror::SetupView {
            peer: "demo".into(),
            name: tr!("Pixel").into(),
            text: tr!("Enter the 6-digit Wi-Fi pairing code Pixel shows.").into(),
            need_code: true,
            ..Default::default()
        });
    }
    // Debug builds only: AIRBRIDGE_DEMO_NOTIFS=1 fills the notification list, to look at it without a phone.
    #[cfg(debug_assertions)]
    if std::env::var_os("AIRBRIDGE_DEMO_NOTIFS").is_some() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let item = |key: &str, app: &str, title: &str, body: &str, ago: u64, reply: bool, acts: &[&str], status: bool| crate::notif::Item {
            peer: "demo".into(),
            key: key.into(),
            device: tr!("Phone").into(),
            app: app.into(),
            title: title.into(),
            body: body.into(),
            ts: now - ago,
            icon: String::new(),
            reply,
            reply_label: tr!("Reply").into(),
            acts: acts.iter().enumerate().map(|(i, a)| (i as u64, a.to_string())).collect(),
            status,
        };
        state.lock().unwrap().notifs = vec![
            item("1", "Messages", "Asha", "See you at 6, the usual place?", 30_000, true, &["Mark as read"], false),
            item("2", "Gmail", "Your order has shipped", "Arriving Thursday. Track your package for live updates on the way.", 600_000, false, &["Archive"], false),
            item("3", "Calendar", "Standup", "In 10 minutes", 4_000_000, false, &[], false),
            item("4", "Spotify", "Now playing", "Some song", 9_000_000, false, &[], true),
        ];
        if let Ok(st) = std::env::var("AIRBRIDGE_DEMO_CALL") {
            let can: Vec<String> = if st == "ringing" { vec!["answer".into(), "decline".into()] } else { vec!["end".into(), "mute".into(), "speaker".into()] };
            state.lock().unwrap().call = Some(crate::notif::CallItem {
                peer: "demo".into(),
                device: tr!("Phone").into(),
                call: features::call::Call { id: "c1".into(), state: st, name: tr!("Asha Kapoor").into(), number: "+91 98765 43210".into(), label: tr!("Mobile").into(), since: Some(now - 42_000), muted: false, speaker: true, can },
                photo: String::new(),
            });
        }
    }
    let (commands, rx) = mpsc::unbounded_channel::<Command>();

    {
        let c = commands.clone();
        window.on_decide(move |conn, accept| {
            let _ = c.send(Command::Decide { conn: conn as u64, accept });
        });
        let c = commands.clone();
        window.on_forget(move |id| {
            let _ = c.send(Command::Forget { id: id.to_string() });
        });
        // Send files: the desktop's file chooser, then the transfer (listed under Transfers).
        let c = commands.clone();
        window.on_send_files(move |id| {
            let _ = c.send(Command::SendFiles { peer: id.to_string() });
        });
        // A received transfer: open its folder in the file manager.
        let s = state.clone();
        window.on_open_transfer(move |key| {
            let st = s.lock().unwrap();
            if let Some(dir) = st.transfers.iter().find(|t| t.key == key.as_str() && t.incoming && t.state == crate::xfer::State::Done).and_then(|t| t.folder.clone()) {
                let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
            }
        });
        // Disconnect a device (it reconnects when it comes back or the user picks it again).
        let c = commands.clone();
        window.on_disconnect(move |id| {
            let _ = c.send(Command::Disconnect { id: id.to_string() });
        });
        let c = commands.clone();
        window.on_set_clipboard_off(move |id, off| {
            let _ = c.send(Command::SetClipboardOff { id: id.to_string(), off });
        });
        let c = commands.clone();
        window.on_unlock_device(move |id| {
            let _ = c.send(Command::Unlock { peer: id.to_string() });
        });
        // Mirror phone: the connected phone's screen (the first, when there are several).
        let (c, s) = (commands.clone(), state.clone());
        window.on_mirror_phone(move || {
            let st = s.lock().unwrap();
            if let Some(d) = st.devices.iter().find(|d| d.connected && d.plat == "android") {
                let (id, name, plat) = (d.id.clone(), d.name.clone(), d.plat.clone());
                drop(st);
                crate::viewer::open(&id, &name, &plat, c.clone());
            }
        });
        window.on_quit(|| {
            let _ = slint::quit_event_loop();
        });
        // Another device's screen in its own window.
        let (c, s) = (commands.clone(), state.clone());
        window.on_show_screen(move |id| {
            let st = s.lock().unwrap();
            if let Some(d) = st.devices.iter().find(|d| d.id == id.as_str()) {
                let (id, name, plat) = (d.id.clone(), d.name.clone(), d.plat.clone());
                drop(st);
                crate::viewer::open(&id, &name, &plat, c.clone());
            }
        });
        let s = state.clone();
        window.on_copy_link(move || {
            let link = s.lock().unwrap().link.clone();
            platform::clipboard::Clipboard::new().set_text(&link);
        });
    }

    let weak = window.as_weak();
    let shared = state.clone();
    let (show_wanted, commands_for_show) = (show, commands.clone());
    std::thread::Builder::new().name("service".into()).spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let notify = move |n: Notice| {
            let mut st = shared.lock().unwrap();
            st.apply(&n);
            let snapshot = st.clone();
            drop(st);
            // --show: that device's screen opens once it is connected and shares it.
            let open_now = matches!((&n, &show_wanted), (Notice::Ready { id, caps, .. }, Some(want)) if id == want && caps.iter().any(|c| c == "mirror_source"));
            if open_now {
                let (c, s) = (commands_for_show.clone(), snapshot.clone());
                let id = show_wanted.clone().unwrap_or_default();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(d) = s.devices.iter().find(|d| d.id == id) {
                        crate::viewer::open(&d.id, &d.name, &d.plat, c.clone());
                    }
                });
            }
            if let Notice::MirrorOffer { id } = &n {
                let (c, s, id) = (commands_for_show.clone(), snapshot.clone(), id.clone());
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(d) = s.devices.iter().find(|d| d.id == id) {
                        crate::viewer::offered(&d.id, &d.name, &d.plat, c.clone());
                    }
                });
            }
            let weak = weak.clone();
            let from_computer = matches!(&n, Notice::Controlled { by: Some(by) } if snapshot.devices.iter().any(|d| d.name == *by && matches!(d.plat.as_str(), "macos" | "windows" | "linux")));
            if let Notice::Started { paired, .. } = &n {
                crate::settings::decide_tips(!paired.is_empty());
            }
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    draw(&w, &snapshot);
                }
                // The first time another computer's pointer comes here: what it can do.
                if from_computer {
                    crate::tips::first_time();
                }
            });
        };
        if let Err(e) = rt.block_on(service::run(addr, notify, rx)) {
            eprintln!("airbridge: {e}");
        }
    })?;

    let guide = guide::GuideWindow::new(state.clone())?;
    {
        let g = guide.clone();
        window.on_open_setup(move || g.show());
    }
    if !background && !crate::settings::load(&net::store::default_dir()).setup_shown {
        guide.show();
    }
    guide.watch(&window);
    // The drop shelf: a drag starting anywhere brings it out (X11, and GNOME through AirBridge's Shell extension).
    {
        let (w, c) = (window.as_weak(), commands.clone());
        crate::shelf::setup(
            move || {
                use slint::Model;
                if !SWITCHES.with(|s| s.borrow().drop_dock) {
                    return vec![];
                }
                w.upgrade().map_or(vec![], |w| w.get_devices().iter().filter(|d| d.connected && d.can_send).map(|d| ShelfTarget { id: d.id, name: d.name, plat: d.plat, tv: d.tv }).collect())
            },
            move |peer, paths| {
                let _ = c.send(Command::SendPaths { peer: peer.into(), paths });
            },
        );
    }
    #[cfg(target_os = "linux")]
    {
        let on_drag = std::sync::Arc::new(|started: bool| {
            let _ = slint::invoke_from_event_loop(move || crate::shelf::drag(started));
        });
        let h = on_drag.clone();
        platform::window::watch_drags(move |s| h(s));
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("AIRBRIDGE_DRAG_EDGE").is_some() {
            // GNOME: AirBridge's Shell extension says when a drag begins (platform::wayland_activity::kwin).
            let h = on_drag.clone();
            platform::wayland_activity::kwin::on_drag(move |s| h(s));
            let gnome = platform::wayland_activity::kwin::start().is_some() && std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("GNOME");
            // Elsewhere: a drag pushed against the right edge brings the dock out.
            if !gnome {
                let h = on_drag.clone();
                platform::window::watch_drag_edge(move |s| h(s));
            }
        }
    }
    // Set up shows only while a step is still undone (checked now and every few seconds: the firewall, login start).
    {
        window.set_setup_needed(!guide.complete());
        let (g, weak) = (guide.clone(), window.as_weak());
        let s = state.clone();
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(3), move || {
            if let Some(w) = weak.upgrade() {
                w.set_setup_needed(!g.complete());
                // Tidy up: finished transfers leave the list once their 5 seconds are over.
                let st = s.lock().unwrap().clone();
                // The widgets follow this computer's battery too.
                #[cfg(target_os = "linux")]
                crate::widgets::write(&st);
                if SWITCHES.with(|x| x.borrow().tidy) && st.finished.values().any(|at| (5..12).contains(&at.elapsed().as_secs())) {
                    draw(&w, &st);
                }
            }
        });
        std::mem::forget(t); // lives as long as the app
    }
    {
        let (w, s, c) = (window.as_weak(), state.clone(), commands.clone());
        window.on_opened(move |page| {
            let Some(w) = w.upgrade() else { return };
            match page.as_str() {
                "time" => {
                    let _ = c.send(Command::ScreenTimeLooking);
                    let now = s.lock().unwrap().clone();
                    draw_screen_time(&w, &now);
                }
                "settings" | "displays" | "clipboard" => w.invoke_open_settings(),
                "language" => {
                    w.set_language_query("".into());
                    fill_languages(&w);
                }
                _ => {}
            }
        });
        // The app's language: at once, in every window.
        show_language(&window);
        let w = window.as_weak();
        window.on_language_search(move |_| {
            if let Some(w) = w.upgrade() {
                fill_languages(&w);
            }
        });
        let (w, s2) = (window.as_weak(), state.clone());
        window.on_choose_language(move |code| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.language = code.into();
            crate::settings::save(&dir, &st);
            crate::words::choose(&st.language);
            crate::words::changed();
            // The widgets are a process of their own: they start again in the new language.
            #[cfg(target_os = "linux")]
            if st.desktop_widgets {
                crate::widgets::set_shown(false);
                crate::widgets::set_shown(true);
            }
            if let Some(w) = w.upgrade() {
                show_language(&w);
                let now = s2.lock().unwrap().clone();
                draw(&w, &now);
            }
        });
        window.on_open_tips(crate::tips::show);
        let (w, s) = (window.as_weak(), state.clone());
        window.on_st_pick(move |i| {
            ST_SEL.with(|c| c.set((i.max(0) as usize, 0)));
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw_screen_time(&w, &now);
            }
        });
        let (w, s) = (window.as_weak(), state.clone());
        window.on_st_step(move |d| {
            ST_SEL.with(|c| {
                let (p, b) = c.get();
                c.set((p, b + d as i64));
            });
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw_screen_time(&w, &now);
            }
        });
    }
    {
        let (c, s) = (commands.clone(), state.clone());
        window.on_connect(move |addr| {
            s.lock().unwrap().connect_error.clear();
            let _ = c.send(Command::Connect { addr: addr.into() });
        });
    }
    {
        let c = commands.clone();
        window.on_rename(move |name| {
            let _ = c.send(Command::Rename { name: name.into() });
        });
    }
    // Pro mirroring: setting it up, using it or not, forgetting it.
    #[cfg(target_os = "linux")]
    {
        use crate::promirror::Setup;
        let c = commands.clone();
        window.on_pro_begin(move |peer, name| {
            let _ = c.send(Command::ProSetup(Setup::Begin { peer: peer.into(), name: name.into(), ip: None }));
        });
        let c = commands.clone();
        window.on_pro_code(move |code| {
            let _ = c.send(Command::ProSetup(Setup::Code(code.into())));
        });
        let c = commands.clone();
        window.on_pro_download(move || {
            let _ = c.send(Command::ProSetup(Setup::Download));
        });
        let c = commands.clone();
        window.on_pro_cancel(move || {
            let _ = c.send(Command::ProSetup(Setup::Cancel));
        });
        let (c, w, s) = (commands.clone(), window.as_weak(), state.clone());
        window.on_pro_enable(move |peer, on| {
            crate::promirror::set_enabled(&peer, on);
            let _ = c.send(Command::ProEnable { peer: peer.into(), on });
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw(&w, &now);
            }
        });
        let (c, w, s) = (commands.clone(), window.as_weak(), state.clone());
        window.on_pro_forget(move |peer| {
            crate::promirror::forget(&peer);
            let _ = c.send(Command::ProForget { peer: peer.into() });
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw(&w, &now);
            }
        });
    }
    // AirWeb in the panel.
    {
        let c = commands.clone();
        window.on_aw_start(move || {
            let _ = c.send(Command::AirWebStart);
        });
        let c = commands.clone();
        window.on_aw_stop(move || {
            let _ = c.send(Command::AirWebStop);
        });
        let c = commands.clone();
        window.on_aw_new_link(move || {
            let _ = c.send(Command::AirWebNewLink);
        });
        let c = commands.clone();
        window.on_aw_ask_short(move || {
            let _ = c.send(Command::AirWebShort);
        });
        let c = commands.clone();
        window.on_aw_add(move || {
            let _ = c.send(Command::AirWebPick);
        });
        let c = commands.clone();
        window.on_aw_remove(move |id| {
            let _ = c.send(Command::AirWebRemove { id: id.max(0) as u64 });
        });
        let s = state.clone();
        window.on_aw_copy(move || {
            if let Some(v) = s.lock().unwrap().airweb.as_ref() {
                platform::clipboard::Clipboard::new().set_text(&v.link);
            }
        });
    }
    // The phone's notifications in the panel.
    {
        use crate::notif::ToNotif;
        let c = commands.clone();
        window.on_notif_open(move |peer, key| {
            let _ = c.send(Command::Notif(ToNotif::Open { peer: peer.into(), key: key.into() }));
        });
        let c = commands.clone();
        window.on_notif_dismiss(move |peer, key| {
            let _ = c.send(Command::Notif(ToNotif::Dismiss { peer: peer.into(), key: key.into() }));
        });
        let c = commands.clone();
        window.on_notif_reply(move |peer, key, text| {
            let _ = c.send(Command::Notif(ToNotif::Reply { peer: peer.into(), key: key.into(), text: text.into() }));
        });
        let c = commands.clone();
        window.on_notif_action(move |peer, key, i| {
            let _ = c.send(Command::Notif(ToNotif::Action { peer: peer.into(), key: key.into(), i: i.max(0) as u64 }));
        });
        let c = commands.clone();
        window.on_call_op(move |peer, id, op| {
            let _ = c.send(Command::Notif(ToNotif::Call { peer: peer.into(), id: id.into(), op: op.into() }));
        });
        let (c, s) = (commands.clone(), state.clone());
        window.on_notif_clear_all(move || {
            for n in s.lock().unwrap().notifs.iter().filter(|n| !n.status) {
                let _ = c.send(Command::Notif(ToNotif::Dismiss { peer: n.peer.clone(), key: n.key.clone() }));
            }
        });
    }
    // Settings, shown in place in the main window: filled in each time it opens.
    {
        let (w, s) = (window.as_weak(), state.clone());
        window.on_open_settings(move || {
            let Some(w) = w.upgrade() else { return };
            let st = crate::settings::load(&net::store::default_dir());
            w.set_autostart(platform::autostart::enabled(&platform::autostart::default_dir()));
            w.set_capture_keyboard(st.capture_keyboard);
            w.set_home_shortcuts(st.home_shortcuts);
            draw_switches(&w, &st);
            let now = s.lock().unwrap().clone();
            draw_displays(&w, &now);
        });
        // Settings › Phone › Ring on this computer.
        let (w, c) = (window.as_weak(), commands.clone());
        window.on_set_ring(move |i| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.call_ring = i.clamp(0, 2) as u8;
            crate::settings::save(&dir, &st);
            let _ = c.send(Command::SettingsChanged);
            if let Some(w) = w.upgrade() {
                draw_switches(&w, &st);
            }
        });
        // Any Settings switch by name, and the clipboard filters.
        let (w, s, c) = (window.as_weak(), state.clone(), commands.clone());
        let updates = crate::update::Updater::start(window.as_weak());
        let (go, later, check) = (updates.clone(), updates.clone(), updates.clone());
        window.on_update_go(move || go.update());
        window.on_update_later(move || later.later());
        window.on_update_check_now(move || check.check());
        window.on_set_flag(move |name, on| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            if st.set_flag(&name, on) {
                crate::settings::save(&dir, &st);
                let _ = c.send(Command::SettingsChanged);
            }
            #[cfg(target_os = "linux")]
            if name == "desktop_widgets" {
                crate::widgets::set_shown(on);
            }
            if name == "update_check" {
                if on { updates.look_now() } else { updates.later() }
            }
            if let Some(w) = w.upgrade() {
                draw_switches(&w, &st);
                let now = s.lock().unwrap().clone();
                draw(&w, &now);
            }
        });
        let (w, c) = (window.as_weak(), commands.clone());
        window.on_clip_add(move |kind, text| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            let text = text.trim().to_string();
            if !text.is_empty() && !st.clip_filters.iter().any(|(k, t)| *k == kind as u8 && *t == text) {
                st.clip_filters.push((kind.clamp(0, 2) as u8, text));
                crate::settings::save(&dir, &st);
                let _ = c.send(Command::SettingsChanged);
            }
            if let Some(w) = w.upgrade() {
                draw_switches(&w, &st);
            }
        });
        let (w, c) = (window.as_weak(), commands.clone());
        window.on_clip_remove(move |i| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            if (i as usize) < st.clip_filters.len() {
                st.clip_filters.remove(i as usize);
                crate::settings::save(&dir, &st);
                let _ = c.send(Command::SettingsChanged);
            }
            if let Some(w) = w.upgrade() {
                draw_switches(&w, &st);
            }
        });
        // The drop dock: send what was dropped to the device picked (or the only one).
        let c = commands.clone();
        let weak = window.as_weak();
        window.on_drop_send(move |peer| {
            let paths = DROPS.with(|d| std::mem::take(&mut *d.borrow_mut()));
            if !paths.is_empty() {
                let _ = c.send(Command::SendPaths { peer: peer.into(), paths });
            }
            if let Some(w) = weak.upgrade() {
                w.set_drop_label("".into());
            }
        });
        let weak = window.as_weak();
        window.on_drop_cancel(move || {
            DROPS.with(|d| d.borrow_mut().clear());
            if let Some(w) = weak.upgrade() {
                w.set_drop_label("".into());
            }
        });
        // Displays: a device dropped on an edge (its middle at `at`), an end pulled, or a tenth more or less of the edge.
        // What is pulled shows at once and is kept when the hand lets go.
        thread_local! { static PULLED: std::cell::RefCell<Option<Layout>> = const { std::cell::RefCell::new(None) }; }
        let (w, s, c) = (window.as_weak(), state.clone(), commands.clone());
        let change: Rc<dyn Fn(&str, &dyn Fn(&mut Layout), bool)> = Rc::new(move |id, how, keep| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            let mut layout = PULLED.with(|p| p.borrow_mut().take()).unwrap_or_else(|| Layout::from_json(&st.layout));
            if layout.map.contains_key(id) {
                how(&mut layout);
            }
            if keep {
                st.layout = layout.to_json();
                crate::settings::save(&dir, &st);
                let _ = c.send(Command::ControlSettings);
            } else {
                PULLED.with(|p| *p.borrow_mut() = Some(layout.clone()));
            }
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw_layout(&w, &now, &layout);
            }
        });
        let f = change.clone();
        window.on_place(move |id, edge, at| {
            f(&id, &|l| {
                let p = l.map[id.as_str()].clone();
                let size = if p.edge.is_some() { p.end - p.start } else { 1.0 };
                let edge = EDGES[edge.clamp(0, 4) as usize];
                // Where it goes decides the order when others are there; alone it takes as much as it had.
                let a = (at as f64 - size / 2.0).clamp(0.0, 1.0 - size);
                l.set(&id, edge, a, a + size, &p.name);
            }, true)
        });
        let f = change.clone();
        window.on_resize(move |id, a, b, done| {
            f(&id, &|l| {
                let name = l.map[id.as_str()].name.clone();
                let edge = l.map[id.as_str()].edge;
                let (a, b) = ((a as f64).clamp(0.0, 1.0), (b as f64).clamp(0.0, 1.0));
                if !done && b - a >= 0.1 {
                    l.set(&id, edge, a, b, &name);
                }
            }, done)
        });
        let f = change.clone();
        window.on_step(move |id, by| {
            f(&id, &|l| {
                let p = l.map[id.as_str()].clone();
                let size = ((p.end - p.start) * 10.0 + by as f64).round().clamp(1.0, 10.0) / 10.0;
                // It grows towards the free side, and from the end when both are free.
                let a = p.start.min(1.0 - size);
                l.set(&id, p.edge, a, a + size, &p.name);
            }, true)
        });
        window.on_align(move |id, i| {
            let a = match i {
                0 => EdgeAlign::Start,
                1 => EdgeAlign::Middle,
                _ => EdgeAlign::End,
            };
            change(&id, &|l| l.align(&id, a), true);
        });
        let (w, s, c) = (window.as_weak(), state.clone(), commands.clone());
        window.on_set_push(move |i| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.push = PUSHES[i.clamp(0, 2) as usize];
            crate::settings::save(&dir, &st);
            let _ = c.send(Command::ControlSettings);
            if let Some(w) = w.upgrade() {
                let now = s.lock().unwrap().clone();
                draw_displays(&w, &now);
            }
        });
        let (w, c) = (window.as_weak(), commands.clone());
        window.on_set_kde_notice_muted(move |on| {
            platform::desktop::set_kde_input_capture_notice_muted(on);
            if let Some(w) = w.upgrade() {
                w.set_kde_notice_muted(platform::desktop::kde_input_capture_notice_muted());
            }
        });
        window.on_retry_edge(move || {
            let _ = c.send(Command::RetryEdge);
        });
        window.on_set_autostart(|on| {
            let exe = std::env::var("APPIMAGE").ok().or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())).unwrap_or_default();
            let _ = platform::autostart::set(&platform::autostart::default_dir(), on, &exe);
        });
        window.on_set_capture_keyboard(|on| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.capture_keyboard = on;
            crate::settings::save(&dir, &st);
        });
        window.on_set_home_shortcuts(|on| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.home_shortcuts = on;
            crate::settings::save(&dir, &st);
        });
    }

    // Closing the window keeps AirBridge running (devices stay connected): with a tray icon the window goes away (the
    // tray opens it again, or quits); without one it minimises.
    #[cfg(target_os = "linux")]
    let tray = crate::tray::start(window.as_weak());
    #[cfg(target_os = "linux")]
    {
        let weak = window.as_weak();
        let c = commands.clone();
        crate::instance::listen(move || crate::tray::show(&weak), move |peer, paths| {
            let _ = c.send(Command::SendPaths { peer, paths });
        });
    }
    #[cfg(not(target_os = "linux"))]
    let tray = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let weak = window.as_weak();
        window.window().on_close_requested(move || {
            if tray.load(std::sync::atomic::Ordering::Relaxed) {
                return slint::CloseRequestResponse::HideWindow;
            }
            if let Some(w) = weak.upgrade() {
                w.window().set_minimized(true);
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    let now = state.lock().unwrap().clone();
    draw(&window, &now);
    drops_setup(&window);
    w_first(&window);
    if !background {
        window.show()?;
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}

/// Settings is the page it opens with: its switches are read before it shows.
fn w_first(w: &MainWindow) {
    w.invoke_open_settings();
}

thread_local! {
    /// App icons by file, loaded once.
    static ICONS: std::cell::RefCell<std::collections::HashMap<String, slint::Image>> = Default::default();
}

thread_local! {
    /// Screen Time: which device (index) and how many days back.
    static ST_SEL: std::cell::Cell<(usize, i64)> = const { std::cell::Cell::new((0, 0)) };
}

/// The Screen Time section: this computer first, then the other devices by name.
fn draw_screen_time(w: &MainWindow, s: &AppState) {
    let mut devs: Vec<(&String, &features::screentime::Device)> = s.screen_time.devices.iter().collect();
    devs.sort_by_key(|(id, d)| (!id.is_empty(), d.name.to_lowercase()));
    let (mut pick, mut back) = ST_SEL.with(|c| c.get());
    pick = pick.min(devs.len().saturating_sub(1));
    back = back.clamp(0, 29);
    ST_SEL.with(|c| c.set((pick, back)));
    let names: Vec<SharedString> = devs.iter().map(|(_, d)| d.name.as_str().into()).collect();
    w.set_st_devices(ModelRc::from(Rc::new(VecModel::from(names))));
    w.set_st_device(pick as i32);
    let (key, label) = crate::screentime::day(back);
    w.set_st_day_label(label.into());
    let Some((_, dev)) = devs.get(pick) else { return };
    let oldest = dev.days.keys().next().cloned().unwrap_or_default();
    w.set_st_can_back(back < 29 && crate::screentime::day(back + 1).0 >= oldest);
    w.set_st_can_forward(back > 0);
    let day = dev.days.get(&key);
    w.set_st_total(day.map_or(tr!("No use"), |d| crate::words::short(&features::screentime::amount(d.secs))).into());
    let extra = day
        .map(|d| [d.unlocks.map(|u| format!("{u} pickup{}", if u == 1 { "" } else { "s" })), d.notifs.map(|n| format!("{n} notification{}", if n == 1 { "" } else { "s" }))].into_iter().flatten().collect::<Vec<_>>().join(" · "))
        .unwrap_or_default();
    w.set_st_extra(extra.into());
    let hours = day.and_then(|d| d.hours).unwrap_or([0; 24]);
    let top = (*hours.iter().max().unwrap_or(&0)).max(1) as f32;
    w.set_st_hours(ModelRc::from(Rc::new(VecModel::from(hours.iter().map(|h| *h as f32 / top).collect::<Vec<f32>>()))));
    let mut apps = day.map(|d| d.apps.clone()).unwrap_or_default();
    apps.sort_by_key(|a| std::cmp::Reverse(a.secs));
    let most = apps.first().map_or(1, |a| a.secs.max(1)) as f32;
    let rows: Vec<StApp> = apps.iter().take(6).map(|a| StApp { name: a.name.as_str().into(), time: crate::words::short(&features::screentime::amount(a.secs)).into(), frac: a.secs as f32 / most }).collect();
    w.set_st_apps(ModelRc::from(Rc::new(VecModel::from(rows))));
}

/// The call card at the top of the panel.
fn draw_call(w: &MainWindow, c: Option<&crate::notif::CallItem>, now: u64) {
    w.set_call_visible(c.is_some());
    let Some(item) = c else { return };
    let call = &item.call;
    w.set_call_peer(item.peer.as_str().into());
    w.set_call_id(call.id.as_str().into());
    w.set_call_name(call.caller().into());
    w.set_call_detail(call.detail().into());
    w.set_call_initials(call.initials().into());
    let photo = (!item.photo.is_empty()).then(|| slint::Image::load_from_path(std::path::Path::new(&item.photo)).ok()).flatten();
    w.set_call_has_photo(photo.is_some());
    w.set_call_photo(photo.unwrap_or_default());
    w.set_call_state(call.state.as_str().into());
    w.set_call_elapsed(call.since.map_or(0, |t| now.saturating_sub(t) / 1000) as i32);
    w.set_call_muted(call.muted);
    w.set_call_speaker(call.speaker);
    w.set_call_can_answer(call.can("answer"));
    w.set_call_can_decline(call.can("decline"));
    w.set_call_can_end(call.can("end"));
    w.set_call_can_mute(call.can("mute"));
    w.set_call_can_speaker(call.can("speaker"));
}

fn notif_row(n: &crate::notif::Item, now: u64) -> NotifRow {
    let icon = if n.icon.is_empty() {
        None
    } else {
        ICONS.with(|c| {
            c.borrow_mut().entry(n.icon.clone()).or_insert_with(|| slint::Image::load_from_path(std::path::Path::new(&n.icon)).unwrap_or_default()).clone().into()
        })
    };
    NotifRow {
        peer: n.peer.as_str().into(),
        key: n.key.as_str().into(),
        app: if n.device.is_empty() { n.app.clone() } else { format!("{} · {}", n.app, n.device) }.into(),
        title: n.title.as_str().into(),
        body: n.body.as_str().into(),
        age: crate::words::short(&crate::notif::age(n.ts, now)).into(),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        reply: n.reply,
        reply_label: n.reply_label.as_str().into(),
        acts: ModelRc::from(Rc::new(VecModel::from(n.acts.iter().map(|(i, l)| NotifAct { i: *i as i32, label: l.as_str().into() }).collect::<Vec<_>>()))),
        status: n.status,
    }
}

/// Displays choices, by index: edges (0 = not used), push strengths.
const EDGES: [Option<Edge>; 5] = [None, Some(Edge::Left), Some(Edge::Right), Some(Edge::Top), Some(Edge::Bottom)];
const PUSHES: [u32; 3] = [60, 100, 160];

/// Displays from the saved layout: every device that can sit on an edge, online or not.
fn draw_displays(w: &MainWindow, s: &AppState) {
    let st = crate::settings::load(&net::store::default_dir());
    draw_layout(w, s, &Layout::from_json(&st.layout));
    w.set_push(PUSHES.iter().position(|p| *p >= st.push).unwrap_or(1) as i32);
    w.set_alt_cross(st.alt_cross);
    w.set_can_lead(crate::control::can_lead());
    let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    w.set_wayland(is_wayland);
    w.set_kde_wayland(is_wayland && platform::desktop::Desktop::detect() == platform::desktop::Desktop::Kde);
    w.set_kde_notice_muted(platform::desktop::kde_input_capture_notice_muted());
    w.set_edge_status(s.edge_status.as_deref().unwrap_or("").into());
    w.set_st_hint(crate::screentime::own_hint().into());
    w.set_screen_label(platform::window::screen_size().map_or("".into(), |(sw, sh)| format!("{sw} × {sh}")).into());
}

fn draw_layout(w: &MainWindow, s: &AppState, layout: &Layout) {
    let mut rows: Vec<PlacementRow> = layout
        .map
        .iter()
        .map(|(id, p)| {
            let edge = EDGES.iter().position(|e| *e == p.edge).unwrap_or(0) as i32;
            let online = s.devices.iter().any(|d| d.id == *id && d.connected);
            let name = s.devices.iter().find(|d| d.id == *id).map_or(p.name.clone(), |d| d.name.clone());
            PlacementRow { id: id.as_str().into(), name: name.into(), online, edge, start: p.start as f32, end: p.end as f32, parked: 0 }
        })
        .collect();
    rows.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    for (i, r) in rows.iter_mut().filter(|r| r.edge == 0).enumerate() {
        r.parked = i as i32;
    }
    rows!(w, get_placements, set_placements, rows);
}

thread_local! {
    /// The QR code of the AirWeb link, made again only when the link changes.
    static AW_QR: std::cell::RefCell<(String, slint::Image)> = Default::default();
}

/// "2.4 MB", "820 KB".
pub fn size_text(n: u64) -> String {
    match n {
        0..=999 => format!("{n} B"),
        1000..=999_999 => format!("{:.0} KB", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.2} GB", n as f64 / 1e9),
    }
}

fn draw_airweb(w: &MainWindow, s: &AppState) {
    let Some(v) = s.airweb.as_ref() else {
        w.set_aw_running(false);
        return;
    };
    w.set_aw_running(true);
    w.set_aw_link(v.link.as_str().into());
    let qr = AW_QR.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != v.link {
            *c = (v.link.clone(), qr::image(&v.link).unwrap_or_default());
        }
        c.1.clone()
    });
    w.set_aw_qr(qr);
    w.set_aw_short(v.short.as_ref().map_or(String::new(), |(code, ttl)| format!("{}/j/{code} · {}", v.base.trim_start_matches("http://"), tr!("{0} min", ttl.div_ceil(60)))).into());
    let mut who = match v.peers.len() {
        0 => tr!("Nobody connected yet.").to_string(),
        1 => tr!("1 device connected: {0}", v.peers[0]),
        n => tr!("{0} devices connected: {1}", n, v.peers.join(" · ")),
    };
    for (name, done, total) in &v.incoming {
        who.push_str(&format!("\n{}", tr!("Receiving {0} · {1}%", name, if *total > 0 { done * 100 / total } else { 0 })));
    }
    w.set_aw_who(who.into());
    let files: Vec<AirFile> = v
        .files
        .iter()
        .map(|(id, name, size, by)| AirFile {
            id: *id as i32,
            name: name.as_str().into(),
            detail: format!("{} · {}", size_text(*size), by.as_ref().map_or(tr!("from this computer"), |b| tr!("from {0}", b))).into(),
        })
        .collect();
    w.set_aw_files(ModelRc::from(Rc::new(VecModel::from(files))));
}

thread_local! {
    /// The switches the drawing depends on (phone battery, tidy up), read when Settings changes.
    static SWITCHES: std::cell::RefCell<crate::settings::Settings> = std::cell::RefCell::new(crate::settings::load(&net::store::default_dir()));
    /// Files dropped on the window, waiting for a device (the drop dock).
    static DROPS: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Every Settings switch and the clipboard filters, as saved.
fn draw_switches(w: &MainWindow, st: &crate::settings::Settings) {
    w.set_drop_dock(st.drop_dock);
    w.set_tidy(st.tidy);
    w.set_update_check(st.update_check);
    w.set_phone_notifs(st.phone_notifs);
    w.set_phone_calls(st.phone_calls);
    w.set_iphone_alerts(st.iphone_alerts);
    w.set_share_notifs(st.share_notifs);
    w.set_desktop_widgets(st.desktop_widgets);
    w.set_preview_space(st.preview_space);
    #[cfg(target_os = "linux")]
    w.set_can_preview(crate::preview::possible());
    w.set_call_ring(st.call_ring as i32);
    w.set_phone_sounds(st.phone_sounds);
    w.set_talk_here(st.talk_here);
    w.set_can_talk_here(crate::callaudio::available());
    w.set_phone_battery(st.phone_battery);
    w.set_track_screen_time(st.track_screen_time);
    w.set_forget_inactive_30d(st.forget_inactive_30d);
    w.set_unlock_on_cross(st.unlock_on_cross);
    w.set_can_unlock_source(crate::unlock::available());
    w.set_wayland(std::env::var_os("WAYLAND_DISPLAY").is_some());
    w.set_st_hint(crate::screentime::own_hint().into());
    let filters: Vec<ClipFilter> = st.clip_filters.iter().map(|(k, t)| ClipFilter { kind: *k as i32, keyword: t.as_str().into() }).collect();
    w.set_clip_filters(ModelRc::from(Rc::new(VecModel::from(filters))));
    SWITCHES.with(|s| *s.borrow_mut() = st.clone());
}

/// The drop dock: files arrived on the window. One device that takes files gets them; with several, the panel asks.
fn dropped(w: &MainWindow, paths: Vec<std::path::PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let label = match paths.len() {
        1 => paths[0].file_name().map_or("1 file".to_string(), |n| n.to_string_lossy().into_owned()),
        n => format!("{n} files"),
    };
    DROPS.with(|d| *d.borrow_mut() = paths);
    use slint::Model;
    let targets: Vec<DeviceRow> = w.get_devices().iter().filter(|d| d.connected && d.can_send).collect();
    match targets.len() {
        0 => {
            DROPS.with(|d| d.borrow_mut().clear());
            crate::xfer::desktop_notice("AirBridge", &tr!("No device that takes files is connected"));
        }
        1 => w.invoke_drop_send(targets[0].id.clone()),
        _ => {
            w.set_drop_label(label.into());
            w.invoke_show("send".into());
        }
    }
}

/// Pro mirroring for a device: 0 not set up, 1 on, 2 off.
fn pro_state(id: &str) -> i32 {
    #[cfg(target_os = "linux")]
    if let Some(r) = crate::promirror::record(id) {
        return if r.enabled { 1 } else { 2 };
    }
    let _ = id;
    0
}

#[cfg(target_os = "linux")]
fn draw_pro(w: &MainWindow, s: &AppState) {
    let Some(v) = s.pro_setup.as_ref() else {
        if w.get_pro_open() && w.get_page() == "pro" {
            w.invoke_show("settings".into());
        }
        w.set_pro_open(false);
        return;
    };
    if !w.get_pro_open() {
        w.invoke_show("pro".into());
    }
    w.set_pro_open(true);
    w.set_pro_name(v.name.as_str().into());
    w.set_pro_text(v.text.as_str().into());
    w.set_pro_error(v.error.as_str().into());
    w.set_pro_need_code(v.need_code);
    w.set_pro_busy(v.busy);
    w.set_pro_can_download(v.can_download);
    w.set_pro_done(v.done);
}

/// `s` is a copy, never the locked state: drawing can open a page, and that reads the state again.
fn draw(w: &MainWindow, s: &AppState) {
    #[cfg(target_os = "linux")]
    crate::widgets::write(s);
    #[cfg(target_os = "linux")]
    draw_pro(w, s);
    draw_airweb(w, s);
    w.set_connect_error(s.connect_error.as_str().into());
    if w.get_page() == "displays" {
        draw_displays(w, s);
    }
    w.set_address(local_address(s.port).into());
    w.set_phone_connected(s.devices.iter().any(|d| d.connected && d.plat == "android"));
    let androids: Vec<_> = s.devices.iter().filter(|d| d.connected && d.plat == "android").collect();
    w.set_tv_only(!androids.is_empty() && androids.iter().all(|d| crate::settings::is_tv(&d.id)));
    w.set_has_iphone(s.devices.iter().any(|d| d.plat == "ios"));
    w.set_device_name(SharedString::from(s.name.as_str()));
    w.set_status(SharedString::from(s.status()));
    w.set_can_unlock_source(crate::unlock::available());
    let rows: Vec<DeviceRow> = s
        .devices
        .iter()
        .map(|d| DeviceRow {
            id: d.id.as_str().into(),
            name: d.name.as_str().into(),
            kind: if crate::settings::is_tv(&d.id) { "Android TV" } else { plat_label(&d.plat) }.into(),
            plat: d.plat.as_str().into(),
            tv: crate::settings::is_tv(&d.id),
            connected: d.connected,
            can_show: d.can_show,
            can_send: d.can_send,
            battery: d.battery.filter(|_| SWITCHES.with(|s| s.borrow().phone_battery)).map_or(String::new(), |(p, c)| if c { format!("{p}% · charging") } else { format!("{p}%") }).into(),
            pro: pro_state(&d.id),
            clipboard_off: d.clipboard_off,
            can_unlock: d.can_unlock,
        })
        .collect();
    w.set_can_send(rows.iter().any(|d| d.connected && d.can_send));
    rows!(w, get_devices, set_devices, rows);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let notifs: Vec<NotifRow> = s.notifs.iter().map(|n| notif_row(n, now)).collect();
    w.set_unread(s.notifs.iter().filter(|n| !n.status).count() as i32);
    rows!(w, get_notifs, set_notifs, notifs);
    draw_call(w, s.call.as_ref(), now);
    if w.get_page() == "time" {
        draw_screen_time(w, s);
    }
    let tidy = SWITCHES.with(|x| x.borrow().tidy);
    let transfers: Vec<TransferRow> = s
        .transfers
        .iter()
        .filter(|t| !tidy || t.state != crate::xfer::State::Done || s.finished.get(&t.key).is_none_or(|at| at.elapsed() < std::time::Duration::from_secs(5)))
        .map(transfer_row)
        .collect();
    rows!(w, get_transfers, set_transfers, transfers);
    if w.get_link() != s.link.as_str() {
        w.set_link(s.link.as_str().into());
        if let Some(img) = qr::image(&s.link) {
            w.set_qr(img);
        }
    }
    match s.prompt() {
        Some(p) => {
            w.set_prompt_conn(p.conn as i32);
            w.set_prompt_title(tr!("{0} ({1}) wants to pair", p.name, plat_label(&p.plat)).into());
            w.set_prompt_digits(format!("{} {}", &p.digits[..3.min(p.digits.len())], &p.digits[3.min(p.digits.len())..]).into());
            w.set_prompt_visible(true);
        }
        None => w.set_prompt_visible(false),
    }
}

// --------------------------------------------------------------------------------- files dropped on the window, the tray

use std::cell::RefCell;

thread_local! {
    /// The main window, for the tray.
    static WINDOW: RefCell<Option<slint::Weak<MainWindow>>> = const { RefCell::new(None) };
    /// A drop is being gathered (its files arrive one event each).
    static PENDING_DROP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Files dragged over and dropped on the window. UI thread, once.
fn drops_setup(w: &MainWindow) {
    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
    WINDOW.with(|p| *p.borrow_mut() = Some(w.as_weak()));
    let weak = w.as_weak();
    w.window().on_winit_window_event(move |_, ev| {
        match ev {
            WindowEvent::HoveredFile(_) => {
                if let Some(w) = weak.upgrade() {
                    w.set_drop_hover(true);
                }
            }
            WindowEvent::HoveredFileCancelled => {
                if let Some(w) = weak.upgrade() {
                    w.set_drop_hover(false);
                }
            }
            WindowEvent::DroppedFile(path) => {
                if !PENDING_DROP.with(|p| p.replace(true)) {
                    DROPS.with(|d| d.borrow_mut().clear());
                    let weak = weak.clone();
                    slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
                        PENDING_DROP.with(|p| p.set(false));
                        if let Some(w) = weak.upgrade() {
                            w.set_drop_hover(false);
                            let paths = DROPS.with(|d| d.borrow().clone());
                            dropped(&w, paths);
                        }
                    });
                }
                DROPS.with(|d| d.borrow_mut().push(path.clone()));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// The tray icon was clicked: the window comes forward, or goes away when it is there. UI thread.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // the tray is Linux-only
pub fn toggle() {
    let Some(w) = WINDOW.with(|w| w.borrow().clone()).and_then(|w| w.upgrade()) else { return };
    if w.window().is_visible() && !w.window().is_minimized() {
        let _ = w.hide();
    } else {
        bring(&w);
    }
}

/// Shows the window and brings it forward.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // the tray is Linux-only
pub fn bring(w: &MainWindow) {
    let _ = w.show();
    w.window().set_minimized(false);
    platform::window::activate_own("AirBridge");
}

/// A model that keeps its rows: what changed is changed in place, so nothing under the pointer jumps or flickers.
fn keep<T: Clone + PartialEq + 'static>(now: ModelRc<T>, rows: Vec<T>) -> Option<ModelRc<T>> {
    use slint::Model;
    let Some(m) = now.as_any().downcast_ref::<VecModel<T>>() else { return Some(ModelRc::new(VecModel::from(rows))) };
    for (i, r) in rows.iter().enumerate() {
        match m.row_data(i) {
            Some(old) if old == *r => {}
            Some(_) => m.set_row_data(i, r.clone()),
            None => m.push(r.clone()),
        }
    }
    while m.row_count() > rows.len() {
        m.remove(m.row_count() - 1);
    }
    None
}

macro_rules! rows {
    ($w:expr, $get:ident, $set:ident, $rows:expr) => {
        if let Some(m) = keep($w.$get(), $rows) {
            $w.$set(m);
        }
    };
}
use rows;

fn show_language(w: &MainWindow) {
    let code = crate::settings::load(&net::store::default_dir()).language;
    let name = crate::words::CHOICES.iter().find(|(c, _)| *c == code).map_or("", |x| x.1);
    let first = crate::tr!("Same as the system");
    w.set_language(if name.is_empty() { first } else { name.to_string() }.into());
    fill_languages(w);
}

/// Settings › Language's list for what is typed in its search: each language's own name, and under it its name in the language
/// the app is shown in now (src/langsearch.rs). ↑ ↓ start on the chosen one, or on the best match.
fn fill_languages(w: &MainWindow) {
    let chosen = crate::settings::load(&net::store::default_dir()).language;
    let query = w.get_language_query().to_string();
    let first = crate::tr!("Same as the system");
    let ui = crate::langsearch::ui_code(&chosen);
    let codes: Vec<&str> = crate::words::CHOICES.iter().map(|(c, _)| *c).collect();
    let rows: Vec<LangRow> = crate::langsearch::filter(&codes, &query, &first)
        .into_iter()
        .map(|c| {
            let own = if c.is_empty() { first.clone() } else { crate::words::CHOICES.iter().find(|(x, _)| *x == c).map_or(c.clone(), |x| x.1.to_string()) };
            // Every language has its second line, also the one whose name is the same in it (#69): the rows stay alike.
            let sub = if c.is_empty() { None } else { crate::langsearch::name_in(&c, &ui) };
            LangRow { chosen: c == chosen, code: c.into(), name: own.into(), sub: sub.unwrap_or_default().into() }
        })
        .collect();
    let at = if query.trim().is_empty() { rows.iter().position(|r| r.chosen).unwrap_or(0) } else { 0 };
    w.set_language_highlight(at as i32);
    w.set_languages(ModelRc::new(VecModel::from(rows)));
}

/// A transfer as the Transfers list shows it: "12 MB of 40 MB · from Pixel", "Saved · from Pixel · Show", "Declined".
fn transfer_row(t: &crate::xfer::Transfer) -> TransferRow {
    use crate::xfer::State;
    let mb = |b: u64| if b >= 1 << 30 { format!("{:.1} GB", b as f64 / (1u64 << 30) as f64) } else if b >= 1 << 20 { format!("{:.0} MB", b as f64 / (1u64 << 20) as f64) } else { format!("{} KB", b.div_ceil(1024)) };
    let who = if t.incoming { tr!("from {0}", t.device) } else { tr!("to {0}", t.device) };
    let (detail, progress) = match &t.state {
        State::Waiting => (tr!("Waiting for {0}…", t.device), -1.0),
        State::Moving => (format!("{} · {who}", tr!("{0} of {1}", mb(t.done), mb(t.total))), if t.total == 0 { 1.0 } else { t.done as f32 / t.total as f32 }),
        State::Done if t.incoming => (tr!("Saved · {0} · Show", who), 1.0),
        State::Done => (tr!("Sent · {0}", who), 1.0),
        State::Failed(why) => (format!("{why} · {who}"), 0.0),
    };
    TransferRow {
        key: t.key.as_str().into(),
        incoming: t.incoming,
        title: t.title.as_str().into(),
        detail: detail.into(),
        progress,
        done: t.state == State::Done,
        failed: matches!(t.state, State::Failed(_)),
    }
}

/// "192.168.1.20:47632": this computer's address on the network and its port, for the header (as the Mac shows).
fn local_address(port: u16) -> String {
    if port == 0 {
        return String::new();
    }
    // The Wi-Fi or wired address, not a VPN's that may carry the default route (#75).
    match net::iface::lan_ipv4() {
        Some(ip) => format!("{ip}:{port}"),
        None => tr!("port {0}", port),
    }
}
