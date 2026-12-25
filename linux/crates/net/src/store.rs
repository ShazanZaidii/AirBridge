//! This device's identity and its paired devices, in `$XDG_CONFIG_HOME/airbridge` (else `~/.config/airbridge`).
//! The files are readable only by the user (0600): the same on every distribution, no keyring service needed.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Me {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Peer {
    pub name: String,
    pub plat: String,
    /// The 32-byte pairing key, base64.
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hw: Option<String>,
    /// "host:port" when this computer reached it by address (it's dialled again while it isn't connected).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<String>,
    /// Clipboard sync disabled for this device.
    #[serde(default, skip_serializing_if = "is_false")]
    pub clipboard_off: bool,
    /// Unix epoch seconds when this device was last seen (0 = unknown/pre-migration, never expires immediately).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_seen: u64,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl Peer {
    pub fn new(name: &str, plat: &str, key: [u8; 32], hw: Option<String>) -> Peer {
        Peer { name: name.into(), plat: plat.into(), key: B64.encode(key), hw, addr: None, clipboard_off: false, last_seen: 0 }
    }
    pub fn key(&self) -> Option<[u8; 32]> {
        B64.decode(&self.key).ok()?.try_into().ok()
    }
}

pub struct Store {
    dir: PathBuf,
    pub me: Me,
    peers: BTreeMap<String, Peer>,
}

pub fn default_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("airbridge")
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

impl Store {
    /// Opens (or creates) the store; a new device gets a fresh UUID and the computer's name.
    pub fn open(dir: &Path) -> io::Result<Store> {
        std::fs::create_dir_all(dir)?;
        let me_path = dir.join("device.json");
        let me = match std::fs::read(&me_path).ok().and_then(|b| serde_json::from_slice::<Me>(&b).ok()) {
            Some(me) => me,
            None => {
                let me = Me {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: gethostname::gethostname().to_string_lossy().into_owned(),
                };
                write_private(&me_path, &serde_json::to_vec_pretty(&me)?)?;
                me
            }
        };
        let peers = std::fs::read(dir.join("peers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Ok(Store { dir: dir.to_path_buf(), me, peers })
    }

    /// Renames this device (§4: `name` tells the connected devices).
    pub fn rename(&mut self, name: &str) -> io::Result<()> {
        self.me.name = name.to_string();
        write_private(&self.dir.join("device.json"), &serde_json::to_vec_pretty(&self.me)?)
    }

    /// A paired device renamed itself.
    pub fn rename_peer(&mut self, id: &str, name: &str) -> io::Result<()> {
        let Some(mut p) = self.peers.get(id).cloned() else { return Ok(()) };
        p.name = name.to_string();
        self.save_peer(id, p)
    }

    pub fn peer(&self, id: &str) -> Option<&Peer> {
        self.peers.get(id)
    }
    pub fn key(&self, id: &str) -> Option<[u8; 32]> {
        self.peers.get(id)?.key()
    }
    pub fn peers(&self) -> impl Iterator<Item = (&String, &Peer)> {
        self.peers.iter()
    }

    /// Stores a pairing, preserving per-device preferences (`clipboard_off`, `last_seen`) when updating an existing entry.
    pub fn save_peer(&mut self, id: &str, mut peer: Peer) -> io::Result<()> {
        if let Some(old) = self.peers.get(id) {
            peer.clipboard_off = peer.clipboard_off || old.clipboard_off;
            if peer.last_seen == 0 {
                peer.last_seen = old.last_seen;
            }
        }
        self.peers.insert(id.into(), peer);
        self.flush()
    }

    pub fn set_clipboard_off(&mut self, id: &str, off: bool) -> io::Result<()> {
        let Some(p) = self.peers.get_mut(id) else { return Ok(()) };
        if p.clipboard_off == off {
            return Ok(());
        }
        p.clipboard_off = off;
        self.flush()
    }

    pub fn is_clipboard_off(&self, id: &str) -> bool {
        self.peers.get(id).is_some_and(|p| p.clipboard_off)
    }

    pub fn touch_last_seen(&mut self, id: &str, now_secs: u64) -> io::Result<()> {
        if now_secs == 0 {
            return Ok(());
        }
        let Some(p) = self.peers.get_mut(id) else { return Ok(()) };
        if p.last_seen == now_secs {
            return Ok(());
        }
        p.last_seen = now_secs;
        self.flush()
    }

    /// Paired devices that are not currently connected, have a recorded `last_seen > 0`, and have not been seen
    /// for at least `days` days. Entries with `last_seen == 0` (pre-migration/unknown) never expire immediately.
    pub fn expired_ids(&self, connected: &HashSet<String>, now_secs: u64, days: u64) -> Vec<String> {
        let cutoff = days.saturating_mul(86_400);
        self.peers
            .iter()
            .filter(|(id, p)| !connected.contains(*id) && p.last_seen > 0 && now_secs.saturating_sub(p.last_seen) >= cutoff)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The device `id` just connected with fingerprint `hw` (and its older ones, `also`): remember the fingerprint, and
    /// remove the entries of earlier installs of the same device (a new id each time). Entries connected right now are
    /// left alone (two installs can run on one device), and so is anything without a fingerprint. Returns the removed ids.
    pub fn tidy(&mut self, id: &str, hw: Option<&str>, also: &[String], connected: &[String]) -> io::Result<Vec<String>> {
        let mut mine: Vec<&str> = also.iter().map(String::as_str).filter(|h| !h.is_empty()).collect();
        if let Some(h) = hw.filter(|h| !h.is_empty()) {
            mine.push(h);
        }
        if mine.is_empty() || !self.peers.contains_key(id) {
            return Ok(vec![]);
        }
        let mut changed = false;
        if let (Some(h), Some(p)) = (hw, self.peers.get_mut(id)) {
            if p.hw.as_deref() != Some(h) {
                p.hw = Some(h.to_string());
                changed = true;
            }
        }
        let gone: Vec<String> = self
            .peers
            .iter()
            .filter(|(other, p)| other.as_str() != id && !connected.contains(other) && p.hw.as_deref().is_some_and(|h| mine.contains(&h)))
            .map(|(other, _)| other.clone())
            .collect();
        let inherit_clip_off = gone.iter().any(|g| self.peers.get(g).is_some_and(|p| p.clipboard_off));
        for g in &gone {
            self.peers.remove(g);
        }
        if inherit_clip_off {
            if let Some(p) = self.peers.get_mut(id) {
                if !p.clipboard_off {
                    p.clipboard_off = true;
                    changed = true;
                }
            }
        }
        if changed || !gone.is_empty() {
            self.flush()?;
        }
        Ok(gone)
    }

    pub fn forget(&mut self, id: &str) -> io::Result<bool> {
        let had = self.peers.remove(id).is_some();
        if had {
            self.flush()?;
        }
        Ok(had)
    }

    fn flush(&self) -> io::Result<()> {
        write_private(&self.dir.join("peers.json"), &serde_json::to_vec_pretty(&self.peers)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn identity_is_created_once() {
        let d = tempfile::tempdir().unwrap();
        let a = Store::open(d.path()).unwrap().me;
        let b = Store::open(d.path()).unwrap().me;
        assert_eq!(a, b);
        assert_eq!(a.id.len(), 36);
    }

    #[test]
    fn peers_survive_and_stay_private() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(d.path()).unwrap();
        s.save_peer("p1", Peer::new("Pixel", "android", [3; 32], Some("hw1".into()))).unwrap();
        let s2 = Store::open(d.path()).unwrap();
        assert_eq!(s2.key("p1"), Some([3; 32]));
        let mode = std::fs::metadata(d.path().join("peers.json")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn reinstall_replaces_the_old_entry() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(d.path()).unwrap();
        s.save_peer("old", Peer::new("Pixel", "android", [1; 32], Some("hw1".into()))).unwrap();
        s.save_peer("other", Peer::new("Pixel", "android", [2; 32], Some("hw2".into()))).unwrap();
        s.save_peer("new", Peer::new("Pixel", "android", [3; 32], Some("hw1".into()))).unwrap();
        s.save_peer("legacy", Peer::new("Pixel", "android", [4; 32], None)).unwrap();
        s.save_peer("busy", Peer::new("Pixel", "android", [5; 32], Some("hw1".into()))).unwrap();
        assert_eq!(s.tidy("new", Some("hw1"), &[], &["busy".into()]).unwrap(), vec!["old".to_string()]);
        assert!(s.peer("old").is_none(), "same hardware, new id");
        assert!(s.peer("other").is_some(), "same name, other hardware: kept");
        assert!(s.peer("legacy").is_some(), "no fingerprint: never guessed at");
        assert!(s.peer("busy").is_some(), "connected right now: left alone");
        // An entry saved under the device's older fingerprint is an earlier install too.
        s.save_peer("older", Peer::new("Pixel", "android", [6; 32], Some("androidid".into()))).unwrap();
        assert_eq!(s.tidy("new", Some("hw1"), &["androidid".into()], &["busy".into()]).unwrap(), vec!["older".to_string()]);
        // And a device that starts sending a fingerprint gets it stored.
        assert_eq!(s.tidy("legacy", Some("hw9"), &[], &[]).unwrap(), Vec::<String>::new());
        assert_eq!(s.peer("legacy").unwrap().hw.as_deref(), Some("hw9"));
        assert!(s.forget("new").unwrap());
        assert!(!s.forget("new").unwrap());
    }

    #[test]
    fn clipboard_off_persists_across_repair_and_reinstall() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(d.path()).unwrap();
        s.save_peer("p1", Peer::new("Pixel", "android", [1; 32], Some("hw1".into()))).unwrap();
        assert!(!s.is_clipboard_off("p1"));
        s.set_clipboard_off("p1", true).unwrap();
        assert!(s.is_clipboard_off("p1"));
        // Persists on disk.
        let mut s2 = Store::open(d.path()).unwrap();
        assert!(s2.is_clipboard_off("p1"));
        // Preserved on save_peer (re-pair with same id).
        s2.save_peer("p1", Peer::new("Pixel", "android", [2; 32], Some("hw1".into()))).unwrap();
        assert!(s2.is_clipboard_off("p1"));
        // Preserved on reinstall (tidy replaces old entry with same hw).
        s2.save_peer("p2", Peer::new("Pixel", "android", [3; 32], Some("hw1".into()))).unwrap();
        assert_eq!(s2.tidy("p2", Some("hw1"), &[], &[]).unwrap(), vec!["p1".to_string()]);
        assert!(s2.is_clipboard_off("p2"));
        // Can be turned back on.
        s2.set_clipboard_off("p2", false).unwrap();
        assert!(!s2.is_clipboard_off("p2"));
    }

    #[test]
    fn inactive_expiry_respects_unknown_connected_and_cutoff() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(d.path()).unwrap();
        let day = 86_400u64;
        let now = 1_700_000_000u64;
        s.save_peer("unknown", Peer::new("Old", "android", [1; 32], None)).unwrap();
        s.save_peer("recent", Peer::new("Recent", "macos", [2; 32], None)).unwrap();
        s.save_peer("stale", Peer::new("Stale", "windows", [3; 32], None)).unwrap();
        s.save_peer("connected_stale", Peer::new("Live", "linux", [4; 32], None)).unwrap();
        s.touch_last_seen("recent", now - 29 * day).unwrap();
        s.touch_last_seen("stale", now - 30 * day).unwrap();
        s.touch_last_seen("connected_stale", now - 60 * day).unwrap();

        let connected: HashSet<String> = ["connected_stale".to_string()].into_iter().collect();
        let expired = s.expired_ids(&connected, now, 30);
        assert_eq!(expired, vec!["stale".to_string()]);
        // Unknown (last_seen == 0) never expires even far in the future.
        assert_eq!(s.expired_ids(&connected, now + 1000 * day, 30), vec!["recent".to_string(), "stale".to_string()]);
        // Persists across reload.
        let s2 = Store::open(d.path()).unwrap();
        assert_eq!(s2.peer("stale").unwrap().last_seen, now - 30 * day);
    }
}
