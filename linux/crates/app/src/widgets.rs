//! AirBridge's desktop widgets on Linux (Batteries, Screen Time), like the Mac's and Windows' widgets.
//!
//! AirBridge writes what they show to ~/.local/share/airbridge/widgets.json whenever it changes ([`write`]); the widgets
//! are a small second process (`airbridge --desktop-widgets`, [`run`]) that reads it. That process always draws through
//! X11 (XWayland on a Wayland session), where every desktop keeps a window under the others, on every workspace and out
//! of the taskbar when asked; it leaves when AirBridge does. Settings › General switches them on.

use std::path::PathBuf;
use std::process::Child;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{DesktopWidgetsWindow, WApp, WBattery};

fn dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).unwrap_or_else(std::env::temp_dir).join("airbridge")
}

pub fn data_path() -> PathBuf {
    dir().join("widgets.json")
}

fn pos_path() -> PathBuf {
    dir().join("widgets-position.json")
}

static LAST: Mutex<String> = Mutex::new(String::new());

/// Keeps widgets.json current (only rewritten when what it says changed).
pub fn write(st: &crate::state::AppState) {
    let devs: Vec<features::widgets::Dev> = st
        .devices
        .iter()
        .filter(|d| d.connected)
        .map(|d| features::widgets::Dev { name: &d.name, plat: &d.plat, battery: d.battery, accessories: &d.accessories })
        .collect();
    let today = features::screentime::day_key(chrono::Local::now().date_naive());
    let v = features::widgets::build(&devs, platform::power::battery(), &st.screen_time, &today);
    let text = v.to_string();
    let mut last = LAST.lock().unwrap();
    if *last == text {
        return;
    }
    let _ = std::fs::create_dir_all(dir());
    let tmp = data_path().with_extension("json.tmp");
    if std::fs::write(&tmp, &text).is_ok() && std::fs::rename(&tmp, data_path()).is_ok() {
        *last = text;
    }
}

static CHILD: Mutex<Option<Child>> = Mutex::new(None);

/// Shows or hides the widgets (Settings › General › Desktop widgets).
pub fn set_shown(on: bool) {
    let mut c = CHILD.lock().unwrap();
    if let Some(ch) = c.as_mut() {
        if ch.try_wait().ok().flatten().is_none() {
            if on {
                return;
            }
            let _ = ch.kill();
            let _ = ch.wait();
        }
        *c = None;
    }
    if on {
        if let Ok(exe) = std::env::current_exe() {
            *c = std::process::Command::new(exe).arg("--desktop-widgets").spawn().ok();
        }
    }
}

/// The widget process.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Through X11, so the desktop keeps it under other windows (XWayland on a Wayland session).
    if std::env::var_os("DISPLAY").is_some() {
        std::env::remove_var("WAYLAND_DISPLAY");
    }
    crate::words::choose(&crate::settings::load(&net::store::default_dir()).language);
    let w = DesktopWidgetsWindow::new()?;
    crate::words!(w);
    let _ = slint::set_xdg_app_id("airbridge");
    let saved: Option<(i32, i32)> = std::fs::read_to_string(pos_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
    w.on_drag_start({
        let weak = w.as_weak();
        move || {
            use slint::winit_030::WinitWindowAccessor;
            if let Some(w) = weak.upgrade() {
                w.window().with_winit_window(|ww| {
                    let _ = ww.drag_window();
                });
            }
        }
    });
    // The window manager carries the drag, so the release never reaches the widgets: where they are is saved from
    // the timer below instead.
    w.on_drag_end(|| {});
    w.on_open_airbridge(|| {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    });
    w.show()?;
    // Top right of the screen, under the panel, unless moved before.
    let place = {
        let weak = w.as_weak();
        move || {
            let Some(w) = weak.upgrade() else { return };
            let pos = saved.or_else(|| {
                use slint::winit_030::WinitWindowAccessor;
                let mut out = None;
                w.window().with_winit_window(|ww| {
                    if let Some(m) = ww.current_monitor().or_else(|| ww.primary_monitor()) {
                        let (mp, ms) = (m.position(), m.size());
                        let size = w.window().size();
                        out = Some((mp.x + ms.width as i32 - size.width as i32 - 24, mp.y + 48));
                    }
                });
                out
            });
            if let Some((x, y)) = pos {
                w.window().set_position(slint::PhysicalPosition::new(x, y));
            }
            platform::window::keep_on_desktop("AirBridge widgets");
        }
    };
    slint::Timer::single_shot(Duration::from_millis(200), place);

    // Follows widgets.json; leaves with AirBridge.
    let parent = std::os::unix::process::parent_id();
    let timer = slint::Timer::default();
    let weak = w.as_weak();
    let mut seen: Option<SystemTime> = None;
    let mut placed: Option<(i32, i32)> = saved;
    let started = std::time::Instant::now();
    let mut tick = move || {
        if std::os::unix::process::parent_id() != parent {
            let _ = slint::quit_event_loop();
            return;
        }
        // Moved by hand: remembered (after the first placing).
        if let Some(w) = weak.upgrade().filter(|_| started.elapsed() > Duration::from_secs(3)) {
            let p = w.window().position();
            if placed != Some((p.x, p.y)) {
                placed = Some((p.x, p.y));
                let _ = std::fs::write(pos_path(), serde_json::json!([p.x, p.y]).to_string());
            }
        }
        let modified = std::fs::metadata(data_path()).and_then(|m| m.modified()).ok();
        if modified.is_none() || modified == seen {
            return;
        }
        seen = modified;
        let (Some(w), Ok(text)) = (weak.upgrade(), std::fs::read_to_string(data_path())) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        fill(&w, &v);
    };
    tick();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), tick);
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn fill(w: &DesktopWidgetsWindow, v: &serde_json::Value) {
    let s = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let bats: Vec<WBattery> = v["batteries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| WBattery { name: s(b, "name").into(), kind: s(b, "kind").into(), pct: b["pct"].as_i64().unwrap_or(0) as i32, charging: b["charging"].as_bool().unwrap_or(false) })
        .collect();
    w.set_batteries(ModelRc::from(std::rc::Rc::new(VecModel::from(bats))));
    let st = &v["screen_time"];
    w.set_st_total(match s(st, "total") { t if t == "under a minute" => format!("< {}", crate::words::short("1m")), t => crate::words::short(&t) }.into()); // the big number has no room for words
    let on = s(st, "devices"); // "On 1 device", "Across 3 devices"
    w.set_st_devices(on.strip_prefix("Across ").and_then(|x| x.strip_suffix(" devices")).map_or_else(|| crate::words::find(&on), |n| crate::tr!("Across {0} devices", n)).into());
    let apps: Vec<WApp> = st["apps"].as_array().into_iter().flatten().map(|a| WApp { name: s(a, "name").into(), time: crate::words::short(&s(a, "time")).into(), frac: a["frac"].as_f64().unwrap_or(0.0) as f32 }).collect();
    w.set_st_apps(ModelRc::from(std::rc::Rc::new(VecModel::from(apps))));
    let hours: Vec<f32> = st["hours"].as_array().into_iter().flatten().map(|h| h.as_f64().unwrap_or(0.0) as f32).collect();
    w.set_st_hours(ModelRc::from(std::rc::Rc::new(VecModel::from(hours))));
}
