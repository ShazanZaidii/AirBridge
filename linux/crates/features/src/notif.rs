//! A phone's notifications on this computer (protocol.md §13.1–§13.2, this computer as `notif_sink`): what the phone
//! has in its shade, in its order and sections, which ones deserve a banner, the app icons, and the commands back
//! (dismiss, reply, press a button, open). And the battery of a device (§14). Pure: the app shows what comes out.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use protocol::message::{msg, Read};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The sender, or None for the phone's own user ("me").
    pub from: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notif {
    pub key: String,
    pub pkg: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub sub: String,
    /// When it was posted (ms since 1970).
    pub ts: u64,
    pub cat: String,
    pub conv: Option<String>,
    pub msgs: Vec<Line>,
    pub reply: bool,
    pub reply_label: String,
    /// Other buttons: index to send back, label.
    pub acts: Vec<(u64, String)>,
    /// A status entry (`ongoing`, `silent`, …): listed, never a banner.
    pub kind: Option<String>,
}

impl Notif {
    pub fn parse(m: &Value) -> Option<Notif> {
        let s = |k: &str| m.s(k).unwrap_or("").to_string();
        let msgs = m
            .get("msgs")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .map(|l| Line { from: if l.get("me").and_then(|v| v.as_bool()) == Some(true) { None } else { Some(l.s("from").unwrap_or("").into()) }, text: l.s("text").unwrap_or("").into() })
                    .collect()
            })
            .unwrap_or_default();
        let acts = m
            .get("acts")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| Some((x.u("i")?, x.s("label")?.to_string()))).collect())
            .unwrap_or_default();
        Some(Notif {
            key: m.s("key")?.into(),
            pkg: s("pkg"),
            app: s("app"),
            title: s("title"),
            text: s("text"),
            sub: s("sub"),
            ts: m.u("ts").unwrap_or(0),
            cat: m.s("cat").unwrap_or("other").into(),
            conv: m.s("conv").map(str::to_string),
            msgs,
            reply: m.get("reply").and_then(|v| v.as_bool()) == Some(true),
            reply_label: m.s("reply_label").unwrap_or("Reply").into(),
            acts,
            kind: m.s("kind").map(str::to_string),
        })
    }

    /// The text to show: the last message of a conversation, else the notification's text.
    pub fn body(&self) -> String {
        match self.msgs.last() {
            Some(l) if self.conv.is_some() => format!("{}: {}", l.from.as_deref().unwrap_or("You"), l.text),
            Some(l) => l.text.clone(),
            None => self.text.clone(),
        }
    }

    pub fn status(&self) -> bool {
        self.kind.is_some()
    }
}

/// What changed, for the desktop.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Show a banner (and play the desktop's sound).
    Banner(Box<Notif>),
    /// This one is gone: close its banner.
    Removed(String),
    /// A command failed on the phone.
    Failed { op: String, reason: String },
}

/// One phone's notifications.
#[derive(Debug, Default)]
pub struct Phone {
    list: HashMap<String, Notif>,
    /// Arrival order, for keys the phone's order doesn't name yet.
    seq: HashMap<String, u64>,
    next: u64,
    order: Vec<String>,
    silent: Vec<String>,
    pub forwarding: bool,
    /// Why not (`off`, `no_access`).
    pub why: Option<String>,
    pub icons: HashMap<String, Vec<u8>>,
}

impl Phone {
    pub fn apply(&mut self, m: &Value) -> Vec<Change> {
        match m.t() {
            Some("notif_state") => {
                self.forwarding = m.get("notifs").and_then(|v| v.as_bool()) == Some(true);
                self.why = if self.forwarding { None } else { m.s("why").map(str::to_string) };
                if self.forwarding {
                    vec![]
                } else {
                    self.clear()
                }
            }
            Some("notif_reset") => self.clear(),
            Some("notif_icon") => {
                if let (Some(pkg), Some(png)) = (m.s("pkg"), m.s("png").and_then(|b| STANDARD.decode(b).ok())) {
                    self.icons.insert(pkg.into(), png);
                }
                vec![]
            }
            Some("notif_post") => {
                let Some(n) = Notif::parse(m) else { return vec![] };
                let alert = m.get("alert").and_then(|v| v.as_bool()) == Some(true) && !n.status();
                self.next += 1;
                self.seq.insert(n.key.clone(), self.next);
                self.list.insert(n.key.clone(), n.clone());
                if alert {
                    vec![Change::Banner(Box::new(n))]
                } else {
                    vec![]
                }
            }
            Some("notif_remove") => match m.s("key").and_then(|k| self.list.remove(k)) {
                Some(n) => vec![Change::Removed(n.key)],
                None => vec![],
            },
            Some("notif_order") => {
                let keys = |k: &str| m.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                self.order = keys("keys");
                self.silent = keys("silent");
                self.seq.clear();
                vec![]
            }
            Some("notif_result") if m.get("ok").and_then(|v| v.as_bool()) == Some(false) => {
                vec![Change::Failed { op: m.s("op").unwrap_or("").into(), reason: m.s("reason").unwrap_or("failed").into() }]
            }
            _ => vec![],
        }
    }

    fn clear(&mut self) -> Vec<Change> {
        self.seq.clear();
        self.order.clear();
        self.silent.clear();
        self.list.drain().map(|(k, _)| Change::Removed(k)).collect()
    }

    pub fn get(&self, key: &str) -> Option<&Notif> {
        self.list.get(key)
    }

    /// As the phone's shade lists them: ordinary ones then the Silent section (status entries and the phone's silent
    /// ones), each in the phone's order; ones posted after the last order on top, newest first.
    pub fn sorted(&self) -> Vec<&Notif> {
        let mut v: Vec<&Notif> = self.list.values().collect();
        let rank = |n: &Notif| -> (bool, i64) {
            let silent = n.status() || self.silent.contains(&n.key);
            let pos = match (self.seq.get(&n.key), self.order.iter().position(|k| *k == n.key)) {
                (Some(s), _) => -(*s as i64),
                (None, Some(p)) => p as i64,
                (None, None) => -(n.ts as i64 / 1000),
            };
            (silent, pos)
        };
        v.sort_by_key(|n| rank(n));
        v
    }

    /// Ordinary notifications (not status entries): the count on the tile.
    pub fn unread(&self) -> usize {
        self.list.values().filter(|n| !n.status() && !self.silent.contains(&n.key)).count()
    }
}

/// `notif_sub`: this computer's switches (§13.2).
pub fn sub(notifs: bool, calls: bool) -> Value {
    json!({"t":"notif_sub","notifs":notifs,"calls":calls})
}
pub fn dismiss(key: &str) -> Value {
    msg("notif_dismiss").str("key", key).build()
}
pub fn reply(key: &str, text: &str) -> Value {
    let text: String = text.chars().take(4000).collect();
    msg("notif_reply").str("key", key).str("text", text).build()
}
pub fn action(key: &str, i: u64) -> Value {
    msg("notif_action").str("key", key).num("i", i).build()
}
pub fn open(key: &str) -> Value {
    msg("notif_open").str("key", key).build()
}

/// A Bluetooth accessory's battery reported inside a peer's `dev_battery` message (§14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryAccessory {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub pct: u8,
    pub charging: bool,
}

/// Normalizes an accessory kind to one of the supported widget kinds.
pub fn normalize_accessory_kind(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "headphones" => "headphones",
        "earbuds" => "earbuds",
        "watch" => "watch",
        "speaker" => "speaker",
        "keyboard" => "keyboard",
        "mouse" => "mouse",
        _ => "accessory",
    }
}

/// §14: a device's battery, `(pct, charging)`.
pub fn battery(m: &Value) -> Option<(u8, bool)> {
    (m.t() == Some("dev_battery")).then(|| (m.u("pct").unwrap_or(0).min(100) as u8, m.get("charging").and_then(|v| v.as_bool()) == Some(true)))
}

/// §14: optional Bluetooth accessories attached to a peer in its `dev_battery` message.
pub fn battery_accessories(m: &Value) -> Vec<BatteryAccessory> {
    if m.t() != Some("dev_battery") {
        return Vec::new();
    }
    let Some(arr) = m.get("accessories").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(pct) = item.get("pct").and_then(|v| v.as_u64()).filter(|&p| p <= 100) else {
            continue;
        };
        let name = item.get("name").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
            .to_string();
        let kind = normalize_accessory_kind(item.get("kind").and_then(|v| v.as_str()).unwrap_or(""));
        let charging = item.get("charging").and_then(|v| v.as_bool()) == Some(true);
        out.push(BatteryAccessory { id, name: name.to_string(), kind: kind.to_string(), pct: pct as u8, charging });
    }
    out
}

/// What a failed command means, for a short notice.
pub fn failure_text(op: &str, reason: &str) -> String {
    let what = match op {
        "reply" => "Couldn't send the reply",
        "action" => "Couldn't press that button",
        "dismiss" => "Couldn't clear it",
        "open" => "Couldn't open it",
        _ => "Couldn't do that",
    };
    let why = match reason {
        "gone" => "the notification is gone",
        "no_reply" => "it takes no reply",
        "no_action" => "that button is gone",
        "off" => "notifications are off on the phone",
        _ => "the phone said no",
    };
    format!("{what}: {why}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(key: &str, alert: bool, extra: Value) -> Value {
        let mut m = json!({"t":"notif_post","key":key,"pkg":"com.whatsapp","app":"WhatsApp","title":"Asha","text":"See you at 6","ts":1000,"cat":"msg","alert":alert});
        if let (Some(o), Some(e)) = (m.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        m
    }

    #[test]
    fn posts_banners_removals_and_resync() {
        let mut p = Phone::default();
        p.apply(&json!({"t":"notif_state","notifs":true,"calls":false}));
        assert!(p.forwarding);
        assert!(matches!(&p.apply(&post("a", true, json!({})))[..], [Change::Banner(n)] if n.title == "Asha"));
        assert!(p.apply(&post("b", false, json!({}))).is_empty(), "a quiet resync: listed, no banner");
        assert!(p.apply(&post("c", true, json!({"kind":"ongoing"}))).is_empty(), "status entries never banner");
        assert_eq!(p.unread(), 2);
        assert_eq!(p.apply(&json!({"t":"notif_remove","key":"a"})), vec![Change::Removed("a".into())]);
        assert_eq!(p.apply(&json!({"t":"notif_reset"})).len(), 2);
        assert!(p.sorted().is_empty());
        p.apply(&post("d", false, json!({})));
        assert_eq!(p.apply(&json!({"t":"notif_state","notifs":false,"why":"no_access"})).len(), 1, "off: everything goes");
        assert_eq!(p.why.as_deref(), Some("no_access"));
    }

    #[test]
    fn the_phones_order_and_sections() {
        let mut p = Phone::default();
        for k in ["a", "b", "c", "s"] {
            p.apply(&post(k, false, json!({})));
        }
        p.apply(&json!({"t":"notif_order","keys":["c","s","a","b"],"silent":["s"]}));
        let keys: Vec<&str> = p.sorted().iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, ["c", "a", "b", "s"], "silent at the bottom");
        p.apply(&post("new", true, json!({})));
        assert_eq!(p.sorted()[0].key, "new", "posted after the order: on top");
    }

    #[test]
    fn conversations_buttons_icons_and_commands() {
        let mut p = Phone::default();
        p.apply(&post("a", true, json!({"conv":"Family","msgs":[{"from":"Asha","text":"Hi"},{"me":true,"text":"Hello"}],"reply":true,"acts":[{"i":1,"label":"Mark as read"}]})));
        let n = p.get("a").unwrap();
        assert_eq!(n.body(), "You: Hello");
        assert!(n.reply);
        assert_eq!(n.acts, vec![(1, "Mark as read".into())]);
        p.apply(&json!({"t":"notif_icon","pkg":"com.whatsapp","png":"iVBORw0KGgo="}));
        assert_eq!(p.icons["com.whatsapp"][..4], [0x89, b'P', b'N', b'G']);
        assert_eq!(reply("a", "On my way")["text"], "On my way");
        assert_eq!(action("a", 1)["i"], 1);
        assert_eq!(sub(true, false)["calls"], false);
        assert_eq!(battery(&json!({"t":"dev_battery","pct":87,"charging":true})), Some((87, true)));
        assert_eq!(
            battery_accessories(&json!({
                "t": "dev_battery",
                "pct": 87,
                "charging": true,
                "accessories": [
                    {"id": "bt-1", "name": "Sony WH-1000XM5", "kind": "headphones", "pct": 80, "charging": false},
                    {"id": "", "name": "Galaxy Buds", "kind": "EARBUDS", "pct": 45, "charging": true},
                    {"id": "bad", "name": "Broken", "kind": "watch", "pct": 140},
                    {"id": "empty", "name": "  ", "kind": "mouse", "pct": 50},
                    {"id": "other", "name": "Stylus", "kind": "pen", "pct": 90}
                ]
            })),
            vec![
                BatteryAccessory { id: "bt-1".into(), name: "Sony WH-1000XM5".into(), kind: "headphones".into(), pct: 80, charging: false },
                BatteryAccessory { id: "Galaxy Buds".into(), name: "Galaxy Buds".into(), kind: "earbuds".into(), pct: 45, charging: true },
                BatteryAccessory { id: "other".into(), name: "Stylus".into(), kind: "accessory".into(), pct: 90, charging: false },
            ]
        );
        assert!(battery_accessories(&json!({"t":"dev_battery","pct":87,"charging":true})).is_empty());
        assert!(matches!(&p.apply(&json!({"t":"notif_result","key":"a","op":"reply","ok":false,"reason":"gone"}))[..], [Change::Failed { .. }]));
        assert_eq!(failure_text("reply", "gone"), "Couldn't send the reply: the notification is gone");
    }
}
