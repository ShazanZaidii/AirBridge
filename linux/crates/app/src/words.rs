//! The app in the user's language. English is the key; the other languages are in assets/words.json, made from i18n/*.json,
//! the same lists for every system (tools/i18n/build.py). What has no translation yet stays English.

use std::collections::HashMap;
use std::sync::RwLock;

/// Code and own name, in the order the list shows them; "" = as the system is set.
pub const CHOICES: [(&str, &str); 14] = [
    ("", ""),
    ("en", "English"),
    ("hi", "हिन्दी"),
    ("bn", "বাংলা"),
    ("ta", "தமிழ்"),
    ("te", "తెలుగు"),
    ("mr", "मराठी"),
    ("gu", "ગુજરાતી"),
    ("kn", "ಕನ್ನಡ"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("ru", "Русский"),
    ("ko", "한국어"),
];

static LIST: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// The language of the desktop, from the usual variables.
fn system() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).map(|v| v.chars().take(2).collect()).unwrap_or_default()
}

fn load(code: &str) -> HashMap<String, String> {
    let code = if code.is_empty() { system() } else { code.to_string() };
    let mut all: HashMap<String, HashMap<String, String>> = serde_json::from_str(include_str!("../assets/words.json")).unwrap_or_default();
    all.remove(&code).unwrap_or_default()
}

/// Uses this language from now on ("" = the desktop's).
pub fn choose(code: &str) {
    *LIST.write().unwrap() = Some(load(code));
}

/// Kannada and Telugu hang letters below others, deeper than the line the window's own font makes.
pub fn deep() -> f32 {
    if find("Settings").starts_with(|c| ('\u{c00}'..='\u{cff}').contains(&c)) { 4.0 } else { 0.0 }
}

/// The text in the user's language, its {0}, {1}… left in.
pub fn find(english: &str) -> String {
    if LIST.read().unwrap().is_none() {
        choose(if cfg!(test) { "en" } else { "" });
    }
    let list = LIST.read().unwrap();
    let Some(d) = list.as_ref().filter(|d| !d.is_empty()) else { return english.into() };
    // One translation for "this PC" and "this Mac", for "Send Files…" and "Send files".
    const ENDS: [char; 3] = ['.', '…', '।'];
    let same = ["PC", "Mac", "iPhone"].iter().fold(english.to_string(), |s, a| s.replace(&format!("his {a}"), "his computer"));
    let Some(t) = d.get(&same.trim_end_matches(ENDS).trim().to_lowercase()) else { return english.into() };
    let bare = t.trim_end_matches(ENDS);
    if english.ends_with('…') {
        format!("{bare}…")
    } else if english.ends_with('.') {
        if t.len() > bare.len() && !t.ends_with('…') { t.clone() } else { format!("{bare}.") }
    } else {
        bare.into()
    }
}

/// [`find`] with {0}, {1}… filled in: `tr!("Send {0} to {1}", file, device)`.
pub fn fill(english: &str, with: &[String]) -> String {
    with.iter().enumerate().fold(find(english), |s, (i, v)| s.replace(&format!("{{{i}}}"), v))
}

/// Messages the other crates write themselves, in English with the name or reason already in them ([`said`]).
const SAID: &[&str] = &[
    "Pro mirroring isn't set up for {0} yet. Choose Set Up Pro Mirroring.",
    "Wireless debugging is off on {0}. Turn it on in Developer options, then try again.",
    "{0} isn't on this Wi-Fi. Join the same network as this computer, then try again.",
    "That code didn't work. Check the 6 digits on the phone and enter them again.",
    "Pairing didn't finish. Open the pairing code again on the phone and retry.",
    "Pairing didn't finish ({0}). Open the pairing code again on the phone and retry.",
    "{0} no longer trusts this computer. Set up Pro mirroring again to pair.",
    "{0} hasn't allowed this computer yet. Check the phone for a prompt, or pair again.",
    "{0} stopped answering. Toggle Wireless debugging off and on, then try again.",
    "The mirroring helper on {0} is out of date. Try again to replace it.",
    "{0} couldn't start screen capture. Try again.",
    "{0} couldn't start screen capture ({1}). Try again.",
    "Pro mirroring needs adb. Install it (the adb or android-tools package), or download it in the setup.",
    "{0} took too long to answer. Check Wi-Fi, then try again.",
    "The connection to {0} ended. Try again.",
    "Another computer is showing {0}",
    "Nobody allowed it on {0}",
    "Not allowed on {0}",
    "Stopped on {0}",
    "Stopped",
    "The connection was too slow",
    "{0} can't encode video for this computer",
    "{0} stopped sharing its screen",
    "{0} is locked",
    "{0} isn't ready to be controlled",
    "{0} is being controlled by {1}",
    "{0} disconnected",
    "Couldn't send the reply",
    "Couldn't press that button",
    "Couldn't clear it",
    "Couldn't open it",
    "Couldn't do that",
    "the notification is gone",
    "it takes no reply",
    "that button is gone",
    "notifications are off on the phone",
    "the phone said no",
    "Couldn't answer the call",
    "Couldn't decline the call",
    "Couldn't end the call",
    "Couldn't mute the call",
    "Couldn't unmute the call",
    "Couldn't change the call",
    "the call is over",
    "AirBridge on the phone isn't allowed to handle calls",
    "calls are off on the phone",
    "The device on that side isn't connected to this computer",
    "Bluetooth (BlueZ) isn't running",
    "Pair {0} with this computer over Bluetooth first.",
    "The phone didn't take this computer as its hands-free device ({0}).",
];

/// Such a message in the user's language ("Pixel 9 is locked"); any other text as it is.
pub fn said(text: &str) -> String {
    if SAID.contains(&text) {
        return find(text);
    }
    // "Couldn't clear it: the notification is gone"
    if let Some((what, why)) = text.split_once(": ").filter(|(a, b)| SAID.contains(a) && SAID.contains(b)) {
        return format!("{}: {}", find(what), find(why));
    }
    SAID.iter().find_map(|s| filled(s, text).map(|with| fill(s, &with))).unwrap_or_else(|| text.into())
}

/// "10m", "3h", "2d", "4h 12m", "now", "under a minute" in the user's language.
pub fn short(text: &str) -> String {
    let parts: Option<Vec<(&str, &str)>> = text.split(' ').map(|p| p.split_at_checked(p.len().saturating_sub(1)).filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).collect();
    match parts.as_deref() {
        Some([(n, "m")]) => crate::tr!("{0}m", n),
        Some([(n, "h")]) => crate::tr!("{0}h", n),
        Some([(n, "d")]) => crate::tr!("{0}d", n),
        Some([(h, "h"), (m, "m")]) => crate::tr!("{0}h {1}m", h, m),
        _ => find(text),
    }
}

/// What stands for {0}, {1} in `text`, when it is `form` filled in.
fn filled(form: &str, text: &str) -> Option<Vec<String>> {
    let fixed: Vec<&str> = form.split(|c| c == '{' || c == '}').step_by(2).collect();
    let mut rest = text.strip_prefix(fixed[0])?;
    let mut with = Vec::new();
    for (i, f) in fixed.iter().enumerate().skip(1) {
        let at = if i + 1 == fixed.len() { rest.len().checked_sub(f.len()).filter(|_| rest.ends_with(f))? } else { rest.find(f)? };
        if at == 0 {
            return None;
        }
        with.push(rest[..at].to_string());
        rest = &rest[at + f.len()..];
    }
    (!with.is_empty()).then_some(with)
}

#[macro_export]
macro_rules! tr {
    ($s:expr $(, $a:expr)* $(,)?) => { $crate::words::fill($s, &[$(format!("{}", $a)),*]) };
}

thread_local! {
    /// Redraws the open windows after the language changed. UI thread.
    static REDRAW: std::cell::RefCell<Vec<Box<dyn Fn()>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn on_change(f: impl Fn() + 'static) {
    REDRAW.with(|r| r.borrow_mut().push(Box::new(f)));
}

pub fn changed() {
    REDRAW.with(|r| r.borrow().iter().for_each(|f| f()));
}

/// Gives a window its texts, and new ones when the language changes.
#[macro_export]
macro_rules! words {
    ($win:expr) => {{
        use slint::ComponentHandle;
        let w = $win.as_weak();
        $win.global::<$crate::ui::W>().on_lookup(|s, _| $crate::words::find(&s).into());
        $win.global::<$crate::ui::W>().on_lookup1(|s, a, _| $crate::words::fill(&s, &[a.to_string()]).into());
        $win.global::<$crate::ui::W>().set_deep($crate::words::deep());
        $crate::words::on_change(move || {
            if let Some(w) = w.upgrade() {
                let g = w.global::<$crate::ui::W>();
                g.set_deep($crate::words::deep());
                g.set_rev(g.get_rev() + 1);
            }
        });
    }};
}

#[cfg(test)]
mod tests {
    #[test]
    fn spelling_does_not_matter() {
        super::choose("de");
        let f = super::find;
        assert_eq!((f("Send files"), f("Send Files…"), f("Send files…")), ("Dateien senden".into(), "Dateien senden…".into(), "Dateien senden…".into()));
        assert_eq!(f("This computer's screen time"), "Bildschirmzeit dieses PCs");
        assert_eq!((f("Nothing here"), f("no such text")), ("Nichts hier".into(), "no such text".into()));
        super::choose("es");
        assert_eq!((f("This PC's keys, working the {0} way."), f("Esc three times leaves it.")), ("Las teclas de esta PC, con funcionamiento de {0}.".into(), "Esc tres veces para salir.".into()));
        // What the other crates write is known too, with its name filled in.
        super::choose("de");
        use features::scrcpy::Fail::*;
        let said = super::said;
        for e in [NotSetUp, WirelessDebuggingOff, NotOnNetwork, WrongCode, PairingFailed(String::new()), PairingFailed("x".into()), NotPaired, Unauthorized, Offline, ServerMismatch, ServerFailed(String::new()), ServerFailed("x".into()), AdbMissing, Timeout, StreamEnded] {
            let m = e.message("Pixel 9");
            assert_ne!(said(&m), m);
            assert_eq!(said(&m).contains("Pixel 9"), m.contains("Pixel 9"), "{m}");
        }
        for (op, reason) in ["reply", "action", "dismiss", "open", "?"].iter().flat_map(|o| ["gone", "no_reply", "no_action", "off", "?"].map(|r| (*o, r))) {
            let m = features::notif::failure_text(op, reason);
            assert!(said(&m) != m && !said(&m).contains("the "), "{m}");
        }
        for (op, reason) in ["answer", "decline", "end", "mute", "unmute", "speaker_on"].iter().flat_map(|o| ["no_call", "no_permission", "off", "?"].map(|r| (*o, r))) {
            let m = features::call::failure(&serde_json::json!({"t": "call_result", "op": op, "ok": false, "reason": reason})).unwrap();
            assert!(said(&m) != m && !said(&m).contains("the "), "{m}");
        }
        assert_eq!((said("Pixel 9 is locked"), said("report.pdf")), ("Pixel 9 ist gesperrt".into(), "report.pdf".into()));
        super::choose("en");
        assert_eq!((f("Send files"), said("Pixel 9 is locked")), ("Send files".into(), "Pixel 9 is locked".into()));
    }

    #[test]
    fn every_language_has_its_list_and_the_placeholders_stay() {
        let all: std::collections::HashMap<String, std::collections::HashMap<String, String>> = serde_json::from_str(include_str!("../assets/words.json")).unwrap();
        for (code, _) in super::CHOICES.iter().skip(2) {
            let d = all.get(*code).unwrap_or_else(|| panic!("no list for {code}"));
            for (en, t) in d {
                for i in 0..5 {
                    let p = format!("{{{i}}}");
                    assert_eq!(en.contains(&p), t.contains(&p), "{code}: {en} -> {t}");
                }
            }
        }
    }
}
