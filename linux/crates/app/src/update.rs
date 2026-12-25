//! New versions without leaving the app: looks shortly after the start and once a day, says so in a small card, and on
//! "Update" downloads, checks and puts the new AppImage in place of this one, then starts it. One request to
//! GitHub, nothing about this computer in it, and a switch in Settings (docs/releasing.md).

use crate::ui::MainWindow;
use base64::{engine::general_purpose::STANDARD, Engine};
use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

const HOME: &str = "https://raw.githubusercontent.com/ShazanZaidii/AirBridge/updates/";
/// Only a list signed with the release key counts, whoever it comes from.
const KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEYK2STp5x4Cz2gYMSchgo8QgI2+rH8YKZudqRelvSr69EKBUILj2iLWeXTF7X0Xph5zgwRmHLQuwqQezrZgzAQA==";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

pub fn genuine(list: &[u8], signature: &str, key: &str) -> bool {
    let check = || -> Option<()> {
        let key = VerifyingKey::from_public_key_der(&STANDARD.decode(key).ok()?).ok()?;
        let s = Signature::from_der(&STANDARD.decode(signature.trim()).ok()?).ok()?;
        key.verify(list, &s).ok()
    };
    check().is_some()
}

/// The download for this system, when the list is newer than `mine`.
pub fn newer(list: &[u8], file: &str, mine: &str) -> Option<Release> {
    let o: serde_json::Value = serde_json::from_slice(list).ok()?;
    let version = o["version"].as_str()?;
    let f = &o["files"][file];
    let r = Release {
        version: version.into(),
        notes: o["notes"].as_str().unwrap_or("").into(),
        url: f["url"].as_str()?.into(),
        size: f["size"].as_u64()?,
        sha256: f["sha256"].as_str()?.to_lowercase(),
    };
    (is_newer(version, mine) && r.size > 0 && r.sha256.len() == 64).then_some(r)
}

pub fn is_newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| s.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut x, mut y) = (parts(a), parts(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

enum Show {
    Nothing,
    Ready(Release),
    Loading(String, f32),
    Installing(String),
    Failed(String),
}

#[derive(Clone)]
pub struct Updater {
    window: slint::Weak<MainWindow>,
    found: Arc<Mutex<Option<Release>>>,
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    checking: Arc<AtomicBool>,
}

/// The AppImage this runs from; a build from source or a package has none and is updated another way.
fn appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
}

fn agent() -> ureq::Agent {
    let tls = ureq::AgentBuilder::new().user_agent("AirBridge").timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(30));
    tls.build()
}

impl Updater {
    pub fn start(window: slint::Weak<MainWindow>) -> Updater {
        let u = Updater { window, found: Default::default(), stop: Default::default(), busy: Default::default(), checking: Default::default() };
        if appimage().is_some() {
            if let Some(w) = u.window.upgrade() {
                w.set_update_can(true);
                w.set_update_status(concat!("AirBridge ", env!("CARGO_PKG_VERSION")).into());
            }
            let me = u.clone();
            let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
                std::thread::sleep(Duration::from_secs(8));
                loop {
                    me.look();
                    std::thread::sleep(Duration::from_secs(24 * 3600));
                }
            });
        }
        u
    }

    /// The newer version in the signed list, if there is one. `Err` when the list can't be read or isn't ours.
    fn find() -> Result<Option<Release>, ()> {
        // For tests: another place to look. What is there still has to be signed.
        let from = std::env::var("AIRBRIDGE_UPDATE_URL").unwrap_or_else(|_| HOME.into());
        let read = |name: &str| -> Option<Vec<u8>> {
            let mut b = Vec::new();
            agent().get(&format!("{from}{name}")).call().ok()?.into_reader().take(256 * 1024).read_to_end(&mut b).ok()?;
            Some(b)
        };
        let (Some(list), Some(signature)) = (read("updates.json"), read("updates.json.sig")) else { return Err(()) };
        if !genuine(&list, &String::from_utf8_lossy(&signature), KEY) {
            eprintln!("airbridge: update: the list of versions is not signed by AirBridge, ignored");
            return Err(());
        }
        Ok(newer(&list, &format!("linux-{}", std::env::consts::ARCH), env!("CARGO_PKG_VERSION")))
    }

    /// Quiet when there is nothing new or no internet.
    fn look(&self) {
        if !crate::settings::load(&net::store::default_dir()).update_check || self.busy.load(Ordering::SeqCst) {
            return;
        }
        let Ok(Some(r)) = Self::find() else { return };
        crate::xfer::desktop_notice(&tr!("AirBridge {0} is ready", r.version), &tr!("Open AirBridge to update. It takes a moment."));
        *self.found.lock().unwrap() = Some(r.clone());
        self.show(Show::Ready(r));
    }

    pub fn look_now(&self) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("update".into()).spawn(move || me.look());
    }

    /// "Check for updates" in Settings: looks now, also with the switch off, and says what it found under the button.
    pub fn check(&self) {
        if self.busy.load(Ordering::SeqCst) || self.checking.swap(true, Ordering::SeqCst) {
            return;
        }
        self.say(tr!("Looking…"));
        let me = self.clone();
        let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
            let found = Self::find();
            me.checking.store(false, Ordering::SeqCst);
            match found {
                Ok(Some(r)) => {
                    me.say(tr!("AirBridge {0} is ready", r.version));
                    if !me.busy.load(Ordering::SeqCst) {
                        *me.found.lock().unwrap() = Some(r.clone());
                        me.show(Show::Ready(r));
                    }
                }
                Ok(None) => me.say(tr!("AirBridge is up to date")),
                Err(()) => me.say(tr!("No connection. Try again in a moment.")),
            }
        });
    }

    /// The line under "Check for updates".
    fn say(&self, what: String) {
        let _ = self.window.upgrade_in_event_loop(move |w| w.set_update_status(what.into()));
    }

    /// Until the next start (or the next day).
    pub fn later(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.show(Show::Nothing);
    }

    pub fn update(&self) {
        let (Some(r), Some(here)) = (self.found.lock().unwrap().clone(), appimage()) else { return };
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop.store(false, Ordering::SeqCst);
        let me = self.clone();
        let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
            let part = here.with_file_name(tr!(".AirBridge-{0}.part", r.version));
            let done = me.put_in_place(&r, &here, &part);
            if done.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            me.busy.store(false, Ordering::SeqCst);
            match done {
                Ok(()) => {
                    eprintln!("airbridge: update: {} is in place, starting it", r.version);
                    // The new one takes over once this one has let go of its port and its tray icon.
                    let _ = std::process::Command::new("/bin/sh")
                        .args(["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\"", "airbridge-update", &std::process::id().to_string()])
                        .arg(&here)
                        .env_remove("APPIMAGE")
                        .env_remove("APPDIR")
                        .env_remove("ARGV0")
                        .env_remove("LD_LIBRARY_PATH")
                        .spawn();
                    std::process::exit(0);
                }
                Err(_) if me.stop.load(Ordering::SeqCst) => {}
                Err(why) => me.show(Show::Failed(why)),
            }
        });
    }

    fn put_in_place(&self, r: &Release, here: &std::path::Path, part: &std::path::Path) -> Result<(), String> {
        let net = || tr!("No connection to the download. Try again in a moment.");
        let wrong = || tr!("The download was not complete or not genuine, so it was thrown away.");
        self.show(Show::Loading(r.version.clone(), 0.0));
        let place = |e: std::io::Error| match e.raw_os_error() {
            Some(28) => tr!("There isn't enough room on this computer.").to_string(),
            _ => tr!("AirBridge can't write to {0}.", here.parent().unwrap_or(here).display()),
        };
        let mut from = agent().get(&r.url).call().map_err(|_| net())?.into_reader();
        let mut to = std::fs::File::create(part).map_err(place)?;
        let (mut sum, mut done, mut shown) = (Sha256::new(), 0u64, u64::MAX);
        let mut b = vec![0u8; 1 << 17];
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(String::new());
            }
            let n = from.read(&mut b).map_err(|_| net())?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > r.size {
                return Err(wrong());
            }
            sum.update(&b[..n]);
            to.write_all(&b[..n]).map_err(place)?;
            let pct = done * 100 / r.size;
            if pct != shown {
                shown = pct;
                self.show(Show::Loading(r.version.clone(), pct as f32 / 100.0));
            }
        }
        if done != r.size || sum.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != r.sha256 {
            return Err(wrong());
        }
        to.sync_all().map_err(place)?;
        drop(to);
        self.show(Show::Installing(r.version.clone()));
        #[cfg(unix)]
        std::fs::set_permissions(part, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(place)?;
        // In one step: whatever happens, there is always a whole AirBridge at this path.
        std::fs::rename(part, here).map_err(place)
    }

    fn show(&self, s: Show) {
        let _ = self.window.upgrade_in_event_loop(move |w| {
            let (title, text, button, part) = match s {
                Show::Nothing => (String::new(), String::new(), String::new(), -1.0),
                Show::Ready(r) => (tr!("AirBridge {0} is ready", r.version), r.notes, tr!("Update ({0} MB)", (r.size / 1_000_000).max(1)), -1.0),
                Show::Loading(v, p) => (tr!("Getting AirBridge {0}", v), String::new(), String::new(), p),
                Show::Installing(v) => (tr!("Installing AirBridge {0}. It opens again by itself.", v), String::new(), String::new(), -1.0),
                Show::Failed(why) => (tr!("The update didn't work"), why, tr!("Try again").into(), -1.0),
            };
            w.set_update_title(title.into());
            w.set_update_text(text.into());
            w.set_update_button(button.into());
            w.set_update_part(part);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Signer, SigningKey};
    use p256::pkcs8::EncodePublicKey;

    fn list() -> String {
        format!(r#"{{"v":1,"version":"3.10.0","notes":"Faster.","files":{{"linux-x86_64":{{"url":"https://x/a","size":12,"sha256":"{}"}}}}}}"#, "a".repeat(64))
    }

    #[test]
    fn only_a_signed_list_counts() {
        let k = SigningKey::from_bytes(&[7u8; 32].into()).unwrap();
        let public = STANDARD.encode(k.verifying_key().to_public_key_der().unwrap().as_bytes());
        let s: Signature = k.sign(list().as_bytes());
        let signature = STANDARD.encode(s.to_der().as_bytes());
        assert!(genuine(list().as_bytes(), &signature, &public));
        assert!(!genuine(list().replace("3.10", "3.11").as_bytes(), &signature, &public), "changed");
        assert!(!genuine(list().as_bytes(), &signature, KEY), "another key");
        assert!(!genuine(list().as_bytes(), "nonsense", &public));
    }

    #[test]
    fn only_a_newer_version_is_offered() {
        let l = list();
        assert_eq!(newer(l.as_bytes(), "linux-x86_64", "3.9.4").unwrap().version, "3.10.0");
        assert!(newer(l.as_bytes(), "linux-x86_64", "3.10.0").is_none());
        assert!(newer(l.as_bytes(), "linux-x86_64", "4.0").is_none(), "never back");
        assert!(newer(l.as_bytes(), "linux-mips", "3.0").is_none());
        assert!(is_newer("3.5", "3.4.9") && !is_newer("3.5", "3.5.0"));
    }
}
