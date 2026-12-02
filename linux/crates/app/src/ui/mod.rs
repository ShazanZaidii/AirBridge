//! The window: runs the service on a background runtime and draws [`AppState`] in the Slint window
//! (ui/main.slint). Notices arrive on the runtime and are applied on the UI thread.

mod guide;
mod qr;

use crate::service::{self, Command, Notice};
use crate::state::{plat_label, AppState};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

slint::include_modules!();

pub fn run(addr: service::LinkHint, background: bool, show: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let window = MainWindow::new()?;
    let state = Arc::new(Mutex::new(AppState::default()));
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
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    draw(&w, &snapshot);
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
    // Set up shows only while a step is still undone (checked now and every few seconds: the firewall, login start).
    {
        window.set_setup_needed(!guide.complete());
        let (g, weak) = (guide.clone(), window.as_weak());
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(3), move || {
            if let Some(w) = weak.upgrade() {
                w.set_setup_needed(!g.complete());
            }
        });
        std::mem::forget(t); // lives as long as the app
    }
    // Settings, shown in place in the main window: filled in each time it opens.
    {
        let w = window.as_weak();
        window.on_open_settings(move || {
            let Some(w) = w.upgrade() else { return };
            let st = crate::settings::load(&net::store::default_dir());
            w.set_autostart(platform::autostart::enabled(&platform::autostart::default_dir()));
            w.set_capture_keyboard(st.capture_keyboard);
            w.set_home_shortcuts(st.home_shortcuts);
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
        crate::instance::listen(move || crate::tray::show(&weak));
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
    draw(&window, &state.lock().unwrap().clone());
    window.show()?;
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn draw(w: &MainWindow, s: &AppState) {
    w.set_device_name(SharedString::from(s.name.as_str()));
    w.set_status(SharedString::from(s.status()));
    let rows: Vec<DeviceRow> = s
        .devices
        .iter()
        .map(|d| DeviceRow { id: d.id.as_str().into(), name: d.name.as_str().into(), kind: plat_label(&d.plat).into(), connected: d.connected, can_show: d.can_show })
        .collect();
    w.set_devices(ModelRc::from(Rc::new(VecModel::from(rows))));
    if w.get_link() != s.link.as_str() {
        w.set_link(s.link.as_str().into());
        if let Some(img) = qr::image(&s.link) {
            w.set_qr(img);
        }
    }
    match s.prompt() {
        Some(p) => {
            w.set_prompt_conn(p.conn as i32);
            w.set_prompt_title(format!("{} ({}) wants to pair", p.name, plat_label(&p.plat)).into());
            w.set_prompt_digits(format!("{} {}", &p.digits[..3.min(p.digits.len())], &p.digits[3.min(p.digits.len())..]).into());
            w.set_prompt_visible(true);
        }
        None => w.set_prompt_visible(false),
    }
}
