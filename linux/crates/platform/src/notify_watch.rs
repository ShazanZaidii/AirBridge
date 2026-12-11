//! This desktop's own notifications, for your other devices (§13 as a source). No desktop lets an app read the
//! notification list, so AirBridge listens on the session bus as a D-Bus monitor (allowed for your own session, no
//! permission asked) for what apps send:
//! - freedesktop notifications (`org.freedesktop.Notifications.Notify`, every desktop), their ids from the server's reply,
//!   and `NotificationClosed` when one goes;
//! - GNOME's GNotification (`org.gtk.Notifications`), which GNOME apps and Flatpak apps (through the portal) use.
//!
//! A freedesktop notification can be cleared from another device (`CloseNotification`); a GNotification can be opened
//! (its default action, asked of the app itself over `org.freedesktop.Application`). AirBridge's own banners are left out.

use std::collections::HashMap;

use tokio::sync::mpsc;
use zbus::message::Type;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, MessageStream};

/// How a GNotification opens: its app and default action.
#[derive(Debug, Clone)]
pub struct Open {
    pub app_id: String,
    pub action: String,
    pub target: Option<OwnedValue>,
}

#[derive(Debug)]
pub enum DeskEvent {
    Posted { key: String, app: String, entry: String, icon: String, title: String, body: String, open: Option<Box<Open>> },
    Closed { key: String },
}

fn str_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        Value::Value(inner) => str_of(inner),
        _ => None,
    }
}

fn bool_of(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Value(inner) => bool_of(inner),
        _ => None,
    }
}

/// Left out: AirBridge's own banners and passing on-screen messages (volume, brightness).
pub fn skip(app: &str, entry: &str, transient: bool) -> bool {
    transient || entry == "airbridge" || app.eq_ignore_ascii_case("airbridge")
}

struct PendingNotify {
    app: String,
    entry: String,
    icon: String,
    title: String,
    body: String,
    replaces: u32,
}

/// Watches until the bus goes; `false` when this session's bus doesn't allow monitoring.
pub async fn watch(tx: mpsc::UnboundedSender<DeskEvent>) -> bool {
    let Ok(builder) = zbus::connection::Builder::session() else { return false };
    let Ok(conn) = builder.build().await else { return false };
    let rules = || -> zbus::Result<Vec<MatchRule<'static>>> {
        Ok(vec![
            MatchRule::builder().msg_type(Type::MethodCall).interface("org.freedesktop.Notifications")?.member("Notify")?.build(),
            MatchRule::builder().msg_type(Type::MethodReturn).sender("org.freedesktop.Notifications")?.build(),
            MatchRule::builder().msg_type(Type::Signal).interface("org.freedesktop.Notifications")?.member("NotificationClosed")?.build(),
            MatchRule::builder().msg_type(Type::MethodCall).interface("org.gtk.Notifications")?.member("AddNotification")?.build(),
            MatchRule::builder().msg_type(Type::MethodCall).interface("org.gtk.Notifications")?.member("RemoveNotification")?.build(),
        ])
    };
    let Ok(rules) = rules() else { return false };
    let Ok(proxy) = zbus::fdo::MonitoringProxy::new(&conn).await else { return false };
    if proxy.become_monitor(&rules, 0).await.is_err() {
        return false;
    }
    let mut stream = MessageStream::from(&conn);
    let mut pending: HashMap<(String, u32), PendingNotify> = HashMap::new();
    use futures_util::StreamExt;
    while let Some(Ok(msg)) = stream.next().await {
        let h = msg.header();
        let member = h.member().map(|m| m.as_str().to_string()).unwrap_or_default();
        let iface = h.interface().map(|i| i.as_str().to_string()).unwrap_or_default();
        match msg.message_type() {
            Type::MethodCall if iface == "org.freedesktop.Notifications" && member == "Notify" => {
                type Args = (String, u32, String, String, String, Vec<String>, HashMap<String, OwnedValue>, i32);
                let Ok((app, replaces, icon, title, body, _actions, hints, _timeout)) = msg.body().deserialize::<Args>() else { continue };
                let entry = hints.get("desktop-entry").and_then(|v| str_of(v)).unwrap_or_default();
                let transient = hints.get("transient").and_then(|v| bool_of(v)).unwrap_or(false);
                if skip(&app, &entry, transient) {
                    continue;
                }
                let icon = if icon.is_empty() { hints.get("image-path").and_then(|v| str_of(v)).unwrap_or_default() } else { icon };
                let Some(sender) = h.sender().map(|s| s.as_str().to_string()) else { continue };
                pending.insert((sender, msg.primary_header().serial_num().get()), PendingNotify { app, entry, icon, title, body, replaces });
                if pending.len() > 200 {
                    pending.clear();
                }
            }
            Type::MethodReturn => {
                let (Some(dest), Some(serial)) = (h.destination().map(|d| d.as_str().to_string()), h.reply_serial()) else { continue };
                let Some(p) = pending.remove(&(dest, serial.get())) else { continue };
                let id: u32 = msg.body().deserialize().unwrap_or(p.replaces);
                if id == 0 {
                    continue;
                }
                let _ = tx.send(DeskEvent::Posted { key: format!("f{id}"), app: p.app, entry: p.entry, icon: p.icon, title: p.title, body: p.body, open: None });
            }
            Type::Signal if member == "NotificationClosed" => {
                if let Ok((id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                    let _ = tx.send(DeskEvent::Closed { key: format!("f{id}") });
                }
            }
            Type::MethodCall if iface == "org.gtk.Notifications" && member == "AddNotification" => {
                let Ok((app_id, id, n)) = msg.body().deserialize::<(String, String, HashMap<String, OwnedValue>)>() else { continue };
                if skip(&app_id, &app_id, false) {
                    continue;
                }
                let title = n.get("title").and_then(|v| str_of(v)).unwrap_or_default();
                let body = n.get("body").and_then(|v| str_of(v)).unwrap_or_default();
                let open = n.get("default-action").and_then(|v| str_of(v)).map(|action| Box::new(Open {
                    app_id: app_id.clone(),
                    action,
                    target: n.get("default-action-target").and_then(|t| t.try_clone().ok()),
                }));
                let _ = tx.send(DeskEvent::Posted { key: format!("g{app_id}/{id}"), app: String::new(), entry: app_id, icon: String::new(), title, body, open });
            }
            Type::MethodCall if iface == "org.gtk.Notifications" && member == "RemoveNotification" => {
                if let Ok((app_id, id)) = msg.body().deserialize::<(String, String)>() {
                    let _ = tx.send(DeskEvent::Closed { key: format!("g{app_id}/{id}") });
                }
            }
            _ => {}
        }
    }
    true
}

/// Clears a freedesktop notification (`CloseNotification`); the server then says `NotificationClosed`.
pub async fn close(id: u32) -> bool {
    let Ok(conn) = zbus::Connection::session().await else { return false };
    conn.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "CloseNotification", &(id,)).await.is_ok()
}

/// Opens a GNotification the way a click on it does: the app's default action (`org.freedesktop.Application`).
pub async fn open(o: &Open) -> bool {
    let Ok(conn) = zbus::Connection::session().await else { return false };
    let path = format!("/{}", o.app_id.replace('.', "/").replace('-', "_"));
    let action = o.action.strip_prefix("app.").unwrap_or(&o.action).to_string();
    let params: Vec<Value> = o.target.iter().filter_map(|t| t.try_clone().ok()).map(Value::from).collect();
    let platform: HashMap<&str, Value> = HashMap::new();
    conn.call_method(Some(o.app_id.as_str()), path.as_str(), Some("org.freedesktop.Application"), "ActivateAction", &(action, params, platform)).await.is_ok()
}

/// An app icon as a PNG to send along (`notif_icon`): an icon name looked up in the hicolor theme or pixmaps, a file
/// path, or a .desktop file's Icon. At most 300 kB.
pub fn icon_png(icon: &str, entry: &str) -> Option<Vec<u8>> {
    let mut names: Vec<String> = Vec::new();
    if !icon.is_empty() {
        names.push(icon.trim_start_matches("file://").to_string());
    }
    if !entry.is_empty() {
        if let Some(i) = desktop_icon(entry) {
            names.push(i);
        }
        names.push(entry.to_string());
    }
    for n in names {
        let p = std::path::Path::new(&n);
        if p.is_absolute() {
            if n.ends_with(".png") {
                if let Some(d) = read_small(p) {
                    return Some(d);
                }
            }
            continue;
        }
        let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        let mut dirs: Vec<std::path::PathBuf> = data.split(':').filter(|d| !d.is_empty()).map(std::path::PathBuf::from).collect();
        if let Some(home) = std::env::var_os("HOME") {
            dirs.insert(0, std::path::PathBuf::from(home).join(".local/share"));
        }
        dirs.push("/var/lib/flatpak/exports/share".into());
        for d in &dirs {
            for size in ["64x64", "48x48", "128x128", "96x96", "256x256", "32x32"] {
                if let Some(b) = read_small(&d.join(format!("icons/hicolor/{size}/apps/{n}.png"))) {
                    return Some(b);
                }
            }
            if let Some(b) = read_small(&d.join(format!("pixmaps/{n}.png"))) {
                return Some(b);
            }
        }
    }
    None
}

fn read_small(p: &std::path::Path) -> Option<Vec<u8>> {
    let d = std::fs::read(p).ok()?;
    (!d.is_empty() && d.len() <= 300_000).then_some(d)
}

fn desktop_icon(entry: &str) -> Option<String> {
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in data.split(':').filter(|d| !d.is_empty()) {
        if let Ok(text) = std::fs::read_to_string(std::path::Path::new(d).join(format!("applications/{entry}.desktop"))) {
            return text.lines().find_map(|l| l.strip_prefix("Icon=")).map(|s| s.trim().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_and_passing_ones_are_left_out() {
        assert!(skip("AirBridge", "", false));
        assert!(skip("Phone", "airbridge", false));
        assert!(skip("Volume", "gnome-settings", true));
        assert!(!skip("Thunderbird", "org.mozilla.Thunderbird", false));
    }
}
