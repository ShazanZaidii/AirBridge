//! Desktop notifications (the freedesktop `org.freedesktop.Notifications` service every desktop runs): banners with
//! buttons, a reply field where the desktop has one (KDE's inline reply), and what the user did with them.

use ashpd::zbus::{self, zvariant::Value, Connection, MatchRule, MessageStream};
use futures_util::StreamExt;
use std::collections::HashMap;

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What the user did with a banner.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A button (by its key); "default" = the banner itself was clicked.
    Action { id: u32, key: String },
    /// Typed into the reply field (KDE).
    Reply { id: u32, text: String },
    /// Gone: 1 expired, 2 dismissed by the user, 3 closed by us.
    Closed { id: u32, reason: u32 },
}

/// A banner: `replaces` = the id of one to update (0 = new); `icon` = an image file path; `actions` = (key, label);
/// `reply` = the reply field's placeholder, shown where the desktop has one.
#[derive(Clone, Copy)]
pub struct Banner<'a> {
    pub replaces: u32,
    pub app: &'a str,
    pub icon: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub actions: &'a [(String, String)],
    pub reply: Option<&'a str>,
    /// An incoming call: urgent, stays up, the desktop's ringtone.
    pub call: bool,
    /// Silent: no sound with it.
    pub quiet: bool,
}

#[derive(Clone)]
pub struct Notifier {
    conn: Connection,
    /// The desktop takes buttons / an inline reply.
    pub actions: bool,
    pub inline_reply: bool,
}

impl Notifier {
    pub async fn new() -> Option<Notifier> {
        let conn = Connection::session().await.ok()?;
        let caps: Vec<String> = conn.call_method(Some(DEST), PATH, Some(DEST), "GetCapabilities", &()).await.ok()?.body().deserialize().ok()?;
        Some(Notifier { actions: caps.iter().any(|c| c == "actions"), inline_reply: caps.iter().any(|c| c == "inline-reply"), conn })
    }

    /// Shows (or with `replaces`, updates) a banner; its id.
    pub async fn show(&self, b: &Banner<'_>) -> Option<u32> {
        let Banner { replaces, app, icon, title, body, actions, reply, call, quiet } = *b;
        let mut list: Vec<&str> = Vec::new();
        if self.actions {
            for (k, l) in actions {
                list.push(k);
                list.push(l);
            }
            if let (Some(_), true) = (reply, self.inline_reply) {
                list.push("inline-reply");
                list.push("Reply");
            }
        }
        let mut hints: HashMap<&str, Value> = HashMap::new();
        hints.insert("desktop-entry", Value::from("airbridge"));
        if quiet {
            hints.insert("suppress-sound", Value::from(true));
        }
        if call {
            hints.insert("category", Value::from("call.incoming"));
            hints.insert("urgency", Value::from(2u8));
            hints.insert("resident", Value::from(true));
            hints.insert("sound-name", Value::from("phone-incoming-call"));
        } else {
            hints.insert("category", Value::from("im.received"));
        }
        if let (Some(p), true) = (reply, self.inline_reply) {
            hints.insert("x-kde-reply-placeholder-text", Value::from(p));
        }
        // A call stays until it's answered or over (0 = never expires).
        let timeout = if call { 0i32 } else { -1 };
        let r = self.conn.call_method(Some(DEST), PATH, Some(DEST), "Notify", &(app, replaces, icon, title, body, list, hints, timeout)).await.ok()?;
        r.body().deserialize::<u32>().ok()
    }

    pub async fn close(&self, id: u32) {
        let _ = self.conn.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(id,)).await;
    }

    /// What the user does with this app's banners (the caller keeps the ids it showed).
    pub async fn events(&self) -> Option<impl futures_util::Stream<Item = Event>> {
        let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(DEST).ok()?.path(PATH).ok()?.build();
        let stream = MessageStream::for_match_rule(rule, &self.conn, Some(64)).await.ok()?;
        Some(stream.filter_map(|m| async move {
            let m = m.ok()?;
            let h = m.header();
            match h.member()?.as_str() {
                "ActionInvoked" => m.body().deserialize::<(u32, String)>().ok().map(|(id, key)| Event::Action { id, key }),
                "NotificationReplied" => m.body().deserialize::<(u32, String)>().ok().map(|(id, text)| Event::Reply { id, text }),
                "NotificationClosed" => m.body().deserialize::<(u32, u32)>().ok().map(|(id, reason)| Event::Closed { id, reason }),
                _ => None,
            }
        }))
    }
}
