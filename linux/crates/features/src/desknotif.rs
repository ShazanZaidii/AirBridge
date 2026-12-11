//! This computer's own notifications on your other devices (§13, as a source, like a phone and the Windows app): the
//! desktop's notifications as `notif_post` / `notif_remove` / `notif_order`. Pure: the desktop side (D-Bus) feeds it.

use serde_json::{json, Value};

/// One of this desktop's notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desk {
    /// The key on the wire: "f<id>" (freedesktop) or "g<app>/<id>" (GNOME's GNotification).
    pub key: String,
    pub pkg: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub ts: u64,
    /// Can be opened from another device (GNotification's default action).
    pub openable: bool,
}

/// At most this many are kept (the oldest go).
pub const MAX: usize = 50;
/// Forgotten after this long (GNOME tells no one when you clear a GNotification).
pub const MAX_AGE_MS: u64 = 12 * 3600 * 1000;

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max - 1).collect::<String>() + "…"
    }
}

/// A freedesktop body is "simple markup": tags go (`<b>`, `<a href…>`, `<img…>`), entities are read, `<br>` is a line.
pub fn plain(body: &str) -> String {
    let mut out = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match (in_tag, c) {
            (false, '<') => {
                in_tag = true;
                tag.clear();
            }
            (true, '>') => {
                in_tag = false;
                let t = tag.trim().to_lowercase();
                if t.starts_with("br") || t == "/p" {
                    out.push('\n');
                }
            }
            (true, c) => tag.push(c),
            (false, c) => out.push(c),
        }
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&");
    out.trim().to_string()
}

/// "org.gnome.Nautilus" → "Nautilus", "thunderbird" → "Thunderbird".
pub fn app_name(app: &str, desktop_entry: &str) -> String {
    let a = app.trim();
    if !a.is_empty() {
        return a.to_string();
    }
    let id = desktop_entry.rsplit('.').next().unwrap_or(desktop_entry);
    let mut c = id.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "This computer".into())
}

pub fn post(d: &Desk, alert: bool) -> Value {
    json!({
        "t": "notif_post",
        "key": d.key,
        "pkg": clip(&d.pkg, 200),
        "app": clip(&d.app, 80),
        "title": clip(&d.title, 200),
        "text": clip(&d.body, 2000),
        "ts": d.ts,
        "cat": "other",
        "reply": false,
        "alert": alert,
    })
}

pub fn remove(key: &str) -> Value {
    json!({"t": "notif_remove", "key": key})
}

pub fn state(on: bool) -> Value {
    if on {
        json!({"t": "notif_state", "notifs": true, "calls": false})
    } else {
        json!({"t": "notif_state", "notifs": false, "calls": false, "why": "off"})
    }
}

pub fn reset() -> Value {
    json!({"t": "notif_reset"})
}

pub fn result(key: &str, op: &str, ok: bool, reason: Option<&str>) -> Value {
    let mut m = json!({"t": "notif_result", "key": key, "op": op, "ok": ok});
    if let (false, Some(r)) = (ok, reason) {
        m["reason"] = json!(r);
    }
    m
}

/// The list as the desktop shows it, newest first.
#[derive(Debug, Default, Clone)]
pub struct List {
    items: Vec<Desk>,
}

/// What a change means for the devices showing the list.
#[derive(Debug, PartialEq)]
pub enum Change {
    Posted(Desk, bool),
    Removed(String),
}

impl List {
    pub fn items(&self) -> &[Desk] {
        &self.items
    }

    pub fn get(&self, key: &str) -> Option<&Desk> {
        self.items.iter().find(|d| d.key == key)
    }

    /// A new or replaced notification; a replaced one doesn't pop up again.
    pub fn post(&mut self, d: Desk) -> Vec<Change> {
        let mut out = Vec::new();
        let replaced = self.items.iter().position(|x| x.key == d.key);
        if let Some(i) = replaced {
            if self.items[i] == d {
                return out;
            }
            self.items.remove(i);
        }
        self.items.insert(0, d.clone());
        out.push(Change::Posted(d, replaced.is_none()));
        while self.items.len() > MAX {
            if let Some(old) = self.items.pop() {
                out.push(Change::Removed(old.key));
            }
        }
        out
    }

    pub fn remove(&mut self, key: &str) -> Option<Change> {
        let i = self.items.iter().position(|x| x.key == key)?;
        self.items.remove(i);
        Some(Change::Removed(key.to_string()))
    }

    /// Drops what's older than [`MAX_AGE_MS`].
    pub fn expire(&mut self, now_ms: u64) -> Vec<Change> {
        let (old, keep): (Vec<Desk>, Vec<Desk>) = self.items.drain(..).partition(|d| now_ms.saturating_sub(d.ts) > MAX_AGE_MS);
        self.items = keep;
        old.into_iter().map(|d| Change::Removed(d.key)).collect()
    }

    pub fn order(&self) -> Value {
        json!({"t": "notif_order", "keys": self.items.iter().map(|d| d.key.clone()).collect::<Vec<_>>(), "silent": []})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(key: &str, ts: u64) -> Desk {
        Desk { key: key.into(), pkg: "thunderbird".into(), app: "Thunderbird".into(), title: "New mail".into(), body: "Hi".into(), ts, openable: false }
    }

    #[test]
    fn markup_becomes_text() {
        assert_eq!(plain("<b>Asha</b>: lunch &amp; a <a href=\"x\">link</a><br/>2nd line"), "Asha: lunch & a link\n2nd line");
        assert_eq!(plain("  1 &lt; 2  "), "1 < 2");
    }

    #[test]
    fn names() {
        assert_eq!(app_name("Firefox", "firefox"), "Firefox");
        assert_eq!(app_name("", "org.gnome.Nautilus"), "Nautilus");
        assert_eq!(app_name("", ""), "This computer");
    }

    #[test]
    fn list_posts_replaces_and_caps() {
        let mut l = List::default();
        assert_eq!(l.post(desk("f1", 1)), vec![Change::Posted(desk("f1", 1), true)]);
        assert!(l.post(desk("f1", 1)).is_empty(), "the same again is nothing");
        let mut d = desk("f1", 2);
        d.body = "Hello".into();
        assert_eq!(l.post(d.clone()), vec![Change::Posted(d, false)]);
        for i in 2..=MAX + 1 {
            l.post(desk(&format!("f{i}"), i as u64));
        }
        assert_eq!(l.items().len(), MAX);
        assert!(l.get("f1").is_none(), "the oldest went");
        assert_eq!(l.order()["keys"][0], json!(format!("f{}", MAX + 1)));
        assert_eq!(l.remove("f5"), Some(Change::Removed("f5".into())));
        assert_eq!(l.remove("f5"), None);
    }

    #[test]
    fn old_ones_expire() {
        let mut l = List::default();
        l.post(desk("f1", 0));
        l.post(desk("f2", MAX_AGE_MS));
        assert_eq!(l.expire(MAX_AGE_MS + 10), vec![Change::Removed("f1".into())]);
        assert_eq!(l.items().len(), 1);
    }

    #[test]
    fn wire() {
        let p = post(&desk("f9", 5), true);
        assert_eq!(p["t"], "notif_post");
        assert_eq!(p["alert"], true);
        assert_eq!(p["reply"], false);
        assert_eq!(result("f9", "open", false, Some("failed"))["reason"], "failed");
        assert!(result("f9", "dismiss", true, None).get("reason").is_none());
        assert_eq!(state(false)["why"], "off");
    }
}
