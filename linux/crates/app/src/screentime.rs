//! Screen time (§15) both ways. This computer's own use is sampled every few seconds (the app in front while someone is
//! at it, X11), kept for a month and sent to devices that show screen time (`screentime_sink`). Other devices' screen time
//! is kept here and shown in the panel's Screen Time section. Both are saved, so they survive a restart.

use crate::service::Notice;
use chrono::{Duration as Days, Local, NaiveDateTime};
use features::screentime::{Accumulator, Board};
use net::host::Sessions;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Sampling period; a gap longer than this between samples isn't counted.
const SAMPLE: Duration = Duration::from_secs(5);
/// Away after this long without a key or mouse movement.
const IDLE_SECS: u64 = 120;
/// Sent to sinks at most this often while the numbers change.
const SEND_EVERY: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub enum ToSt {
    Ready { peer: String, caps: Vec<String> },
    Message { peer: String, name: String, plat: String, msg: Value },
    Gone { peer: String },
    Forget { peer: String },
    /// The panel's Screen Time opened: ask the devices for fresh numbers.
    Looking,
    /// "This computer's screen time" changed in Settings.
    Settings,
}

pub fn is_st(t: &str) -> bool {
    matches!(t, "screen_time" | "screen_time_request" | "screen_time_icon")
}

/// This computer tracks its own screen time (X11).
/// This desktop can tell how long it's used (X11; on Wayland, ext-idle-notify or GNOME's IdleMonitor). Asked once.
pub fn can_track() -> bool {
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAN.get_or_init(platform::activity::Activity::available)
}

/// Settings › Screen Time's line under "This computer's screen time".
pub fn own_hint() -> &'static str {
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().split(':').any(|d| d == "GNOME");
    match (can_track(), std::env::var_os("WAYLAND_DISPLAY").is_some() && gnome) {
        (false, _) => "This desktop doesn't tell apps how long it's in use, so this computer can't count its own",
        (true, true) => "Count it and share it with your devices (GNOME doesn't tell apps which window is in front, so without the apps)",
        (true, false) => "Count it and share it with your devices",
    }
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).unwrap_or_else(std::env::temp_dir).join("airbridge")
}

fn load(name: &str) -> Value {
    std::fs::read(data_dir().join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

fn save(name: &str, v: &Value) {
    let _ = std::fs::create_dir_all(data_dir());
    let path = data_dir().join(name);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

fn now_local() -> NaiveDateTime {
    Local::now().naive_local()
}

/// The board the panel shows: every device, and this computer first.
fn shown(board: &Board, mine: &Accumulator) -> Board {
    let mut b = board.clone();
    if !mine.days.is_empty() {
        b.apply("", "This computer", "linux", &mine.message(now_local().date(), 30, 50));
    }
    b
}

pub async fn run(sessions: Sessions, notify: Arc<dyn Fn(Notice) + Send + Sync>, mut rx: mpsc::UnboundedReceiver<ToSt>) {
    let mine = Arc::new(Mutex::new(Accumulator::from_json(&load("screentime.json"))));
    let mut board = Board::from_json(&load("screentime-devices.json"));
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Settings › Screen Time: count and share this computer's own.
    let tracking = Arc::new(std::sync::atomic::AtomicBool::new(crate::settings::load(&net::store::default_dir()).track_screen_time));
    let mine_on = |t: &Arc<std::sync::atomic::AtomicBool>| can_track() && t.load(std::sync::atomic::Ordering::Relaxed);
    if can_track() {
        let (mine, changed, tracking) = (mine.clone(), changed.clone(), tracking.clone());
        let _ = std::thread::Builder::new().name("screen-time".into()).spawn(move || {
            let Some(act) = platform::activity::Activity::open(IDLE_SECS) else { return };
            let mut last = now_local();
            let mut saved = Instant::now();
            loop {
                std::thread::sleep(SAMPLE);
                let now = now_local();
                let away = !tracking.load(std::sync::atomic::Ordering::Relaxed) || act.idle_secs().is_none_or(|s| s >= IDLE_SECS);
                if !away && (now - last).num_seconds() <= SAMPLE.as_secs() as i64 * 3 {
                    if let Some((id, name)) = act.front() {
                        let mut m = mine.lock().unwrap();
                        m.add(&id, &name, last, now);
                        m.prune(31);
                        changed.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                last = now;
                if saved.elapsed() > Duration::from_secs(60) {
                    saved = Instant::now();
                    save("screentime.json", &mine.lock().unwrap().to_json());
                }
            }
        });
    }
    notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap())));

    // Who shows screen time, who sends it, and when each last asked.
    let mut sinks: Vec<String> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    let mut asked: HashMap<String, Instant> = HashMap::new();
    let mut tick = tokio::time::interval(SEND_EVERY);
    let mut refresh = tokio::time::interval(Duration::from_secs(60));
    let message = |mine: &Arc<Mutex<Accumulator>>| mine.lock().unwrap().message(now_local().date(), 14, 20);
    loop {
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { return };
                match m {
                    ToSt::Ready { peer, caps, .. } => {
                        if caps.iter().any(|c| c == "screentime_sink") && can_track() {
                            sinks.push(peer.clone());
                            if mine_on(&tracking) {
                                sessions.send(&peer, message(&mine));
                            }
                        }
                        if caps.iter().any(|c| c == "screentime_source") {
                            sources.push(peer);
                        }
                    }
                    ToSt::Gone { peer } => {
                        sinks.retain(|p| *p != peer);
                        sources.retain(|p| *p != peer);
                    }
                    ToSt::Forget { peer } => {
                        board.forget(&peer);
                        save("screentime-devices.json", &board.to_json());
                        notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap())));
                    }
                    ToSt::Message { peer, name, plat, msg } => match msg.get("t").and_then(|t| t.as_str()) {
                        Some("screen_time") => {
                            if board.apply(&peer, &name, &plat, &msg) {
                                save("screentime-devices.json", &board.to_json());
                                notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap())));
                            }
                        }
                        // §15: answered at once, at most every 10 s per device.
                        Some("screen_time_request") if mine_on(&tracking) && asked.get(&peer).is_none_or(|t| t.elapsed() > Duration::from_secs(10)) => {
                            asked.insert(peer.clone(), Instant::now());
                            sessions.send(&peer, message(&mine));
                        }
                        _ => {}
                    },
                    ToSt::Settings => {
                        tracking.store(crate::settings::load(&net::store::default_dir()).track_screen_time, std::sync::atomic::Ordering::Relaxed);
                        notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap())));
                    }
                    ToSt::Looking => {
                        for p in &sources {
                            sessions.send(p, json!({"t":"screen_time_request"}));
                        }
                        notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap())));
                    }
                }
            }
            _ = tick.tick() => {
                if changed.swap(false, std::sync::atomic::Ordering::Relaxed) && mine_on(&tracking) {
                    let m = message(&mine);
                    for p in &sinks {
                        sessions.send(p, m.clone());
                    }
                }
            }
            _ = refresh.tick() => notify(Notice::ScreenTime(shown(&board, &mine.lock().unwrap()))),
        }
    }
}

/// Which day `back` days before today is, and its label ("Today", "Yesterday", "Mon 8 Dec").
pub fn day(back: i64) -> (String, String) {
    let d = now_local().date() - Days::days(back.max(0));
    let label = match back {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => d.format("%a %-d %b").to_string(),
    };
    (features::screentime::day_key(d), label)
}
