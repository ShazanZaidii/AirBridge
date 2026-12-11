//! The ring of an incoming phone call on this computer (§13.5): the desktop's "phone-incoming-call" sound, played again
//! and again until it stops. The sound comes from the installed sound theme (freedesktop), played with whichever player
//! the desktop has (PipeWire's pw-play, PulseAudio's paplay, libcanberra); without any the call banner's own sound rings
//! instead.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_millis(3_200);

/// How this desktop plays the sound.
#[derive(Debug, Clone)]
enum Player {
    File(&'static str, PathBuf),
    Canberra,
}

fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

fn sound_file() -> Option<PathBuf> {
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for dir in data.split(':').filter(|d| !d.is_empty()) {
        for theme in ["freedesktop", "ubuntu", "Yaru", "ocean", "oxygen"] {
            for ext in ["oga", "ogg", "wav"] {
                let p = PathBuf::from(dir).join(format!("sounds/{theme}/stereo/phone-incoming-call.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn player() -> Option<Player> {
    static P: std::sync::OnceLock<Option<Player>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        if let Some(f) = sound_file() {
            for cmd in ["pw-play", "paplay"] {
                if on_path(cmd) {
                    return Some(Player::File(cmd, f));
                }
            }
        }
        on_path("canberra-gtk-play").then_some(Player::Canberra)
    })
    .clone()
}

/// This computer can ring by itself (else the call banner's sound is the ring).
pub fn available() -> bool {
    player().is_some()
}

fn play(p: &Player) -> Option<Child> {
    let mut c = match p {
        Player::File(cmd, f) => {
            let mut c = Command::new(cmd);
            c.arg(f);
            c
        }
        Player::Canberra => {
            let mut c = Command::new("canberra-gtk-play");
            c.args(["-i", "phone-incoming-call", "-d", "AirBridge call"]);
            c
        }
    };
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// A ring in progress; it stops when dropped or stopped.
pub struct Ringing {
    stop: Arc<AtomicBool>,
}

impl Ringing {
    pub fn start() -> Option<Ringing> {
        let p = player()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("ring".into())
            .spawn(move || {
                // At most 60 s, as a phone's own ring.
                let until = Instant::now() + Duration::from_secs(60);
                while !flag.load(Ordering::Relaxed) && Instant::now() < until {
                    let started = Instant::now();
                    let mut child = play(&p);
                    while started.elapsed() < EVERY && !flag.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if let Some(c) = child.as_mut() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                }
            })
            .ok()?;
        Some(Ringing { stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Ringing {
    fn drop(&mut self) {
        self.stop();
    }
}
