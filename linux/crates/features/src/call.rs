//! A phone's calls on this computer (protocol.md §13.3, §13.5, this computer as `call_sink`): the call's state, who is
//! calling, and the actions back (answer, decline, end, mute, speaker). The audio stays on the phone. Pure.

use protocol::message::{msg, Read};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    /// `ringing`, `active`, `held` or `ended`.
    pub state: String,
    pub name: String,
    pub number: String,
    /// The number's type in the phone's contacts ("Mobile"), shown only with a name.
    pub label: String,
    /// When it was answered (ms since 1970).
    pub since: Option<u64>,
    pub muted: bool,
    pub speaker: bool,
    /// What may be offered: answer, decline, end, mute, speaker.
    pub can: Vec<String>,
}

impl Call {
    pub fn parse(m: &Value) -> Option<Call> {
        if m.t() != Some("call_state") {
            return None;
        }
        let b = |k: &str| m.get(k).and_then(|v| v.as_bool()) == Some(true);
        Some(Call {
            id: m.s("id")?.into(),
            state: m.s("state")?.into(),
            name: m.s("name").unwrap_or("").into(),
            number: m.s("number").unwrap_or("").into(),
            label: m.s("label").unwrap_or("").into(),
            since: m.u("since"),
            muted: b("muted"),
            speaker: b("speaker"),
            can: m.get("can").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        })
    }

    pub fn can(&self, op: &str) -> bool {
        self.can.iter().any(|c| c == op)
    }

    /// The name, else the number, else "Unknown Caller" (§13.5).
    pub fn caller(&self) -> String {
        if !self.name.is_empty() {
            self.name.clone()
        } else if !self.number.is_empty() {
            self.number.clone()
        } else {
            "Unknown Caller".into()
        }
    }

    /// The line under the caller: the label and number with a name ("Mobile · +91 98765 43210").
    pub fn detail(&self) -> String {
        if self.name.is_empty() {
            return String::new();
        }
        match (self.label.is_empty(), self.number.is_empty()) {
            (false, false) => format!("{} · {}", self.label, self.number),
            (true, false) => self.number.clone(),
            (false, true) => self.label.clone(),
            (true, true) => String::new(),
        }
    }

    /// Up to two initials for the grey disc when there's no photo ("" = the person glyph).
    pub fn initials(&self) -> String {
        if self.name.is_empty() {
            return String::new();
        }
        self.name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphabetic())).take(2).flat_map(|c| c.to_uppercase()).collect()
    }
}

/// `call_action`: answer, decline, end, mute, unmute, speaker_on, speaker_off.
pub fn action(id: &str, op: &str) -> Value {
    msg("call_action").str("id", id).str("op", op).build()
}

/// A failed `call_result`, as a short notice; None when it worked.
pub fn failure(m: &Value) -> Option<String> {
    if m.t() != Some("call_result") || m.get("ok").and_then(|v| v.as_bool()) != Some(false) {
        return None;
    }
    let why = match m.s("reason").unwrap_or("") {
        "no_call" => "the call is over",
        "no_permission" => "AirBridge on the phone isn't allowed to handle calls",
        "off" => "calls are off on the phone",
        _ => "the phone said no",
    };
    Some(format!("Couldn't {} the call: {why}", m.s("op").unwrap_or("change")))
}

/// "0:42", "12:05", "1:02:09".
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn calls_parse_and_name_the_caller() {
        let c = Call::parse(&json!({"t":"call_state","id":"c1","state":"ringing","name":"Asha Kapoor","number":"+91 98765 43210","label":"Mobile","can":["answer","decline"]})).unwrap();
        assert_eq!((c.caller(), c.detail(), c.initials()), ("Asha Kapoor".into(), "Mobile · +91 98765 43210".into(), "AK".into()));
        assert!(c.can("answer") && !c.can("end"));
        let n = Call::parse(&json!({"t":"call_state","id":"c2","state":"active","number":"+1 555","since":5,"muted":true,"can":["end"]})).unwrap();
        assert_eq!((n.caller(), n.detail(), n.initials(), n.since, n.muted), ("+1 555".into(), String::new(), String::new(), Some(5), true));
        assert_eq!(Call::parse(&json!({"t":"call_state","id":"c3","state":"ended"})).unwrap().caller(), "Unknown Caller");
        assert!(Call::parse(&json!({"t":"call_state","state":"ringing"})).is_none());
    }

    #[test]
    fn actions_results_and_durations() {
        assert_eq!(action("c1", "answer"), json!({"t":"call_action","id":"c1","op":"answer"}));
        assert_eq!(failure(&json!({"t":"call_result","op":"answer","ok":false,"reason":"no_call"})).as_deref(), Some("Couldn't answer the call: the call is over"));
        assert_eq!(failure(&json!({"t":"call_result","op":"answer","ok":true})), None);
        assert_eq!((duration(42), duration(725), duration(3729)), ("0:42".into(), "12:05".into(), "1:02:09".into()));
    }
}
