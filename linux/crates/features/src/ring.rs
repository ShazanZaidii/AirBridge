//! Where a phone call rings (§13.5): whether this computer rings, and "one computer rings" (`call_ring_claim` /
//! `call_ring_pick`). Pure: times are milliseconds on one clock, the caller passes them in.
//!
//! Smart, as on the Mac and Windows: it rings when you're at this computer (input in the last 10 s), not while you're
//! using the phone (the more recent input wins), and otherwise only with recent input (this computer reads no phone
//! beacon, so input in the last 60 s stands in for "near"). "At the computer" only switches on during a call, using the
//! phone can take over at any time, and a ring only starts within the first 3 s.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Smart,
    Always,
    Never,
}

impl Mode {
    pub fn from_index(i: u8) -> Mode {
        match i {
            1 => Mode::Always,
            2 => Mode::Never,
            _ => Mode::Smart,
        }
    }
}

/// `call_presence`: what the phone knows about its user, and when it arrived.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Presence {
    pub screen: bool,
    pub locked: bool,
    pub touch: bool,
    pub idle_ms: Option<u64>,
    pub at_ms: u64,
}

impl Presence {
    pub fn parse(m: &Value, now_ms: u64) -> Option<Presence> {
        if m.get("t")?.as_str()? != "call_presence" {
            return None;
        }
        Some(Presence {
            screen: m.get("screen").and_then(Value::as_bool).unwrap_or(false),
            locked: m.get("locked").and_then(Value::as_bool).unwrap_or(true),
            touch: m.get("touch").and_then(Value::as_bool).unwrap_or(false),
            idle_ms: m.get("idle_ms").and_then(Value::as_u64),
            at_ms: now_ms,
        })
    }

    /// Ms since the phone was last touched, now (the time since the message arrived added).
    pub fn idle_now(&self, now_ms: u64) -> Option<u64> {
        self.idle_ms.map(|i| i + now_ms.saturating_sub(self.at_ms))
    }

    /// The phone is in use: lit and unlocked, and (when it reports taps) touched in the last 10 s.
    pub fn in_use(&self, now_ms: u64) -> bool {
        self.screen && !self.locked && (!self.touch || self.idle_now(now_ms).is_some_and(|i| i < 10_000))
    }
}

pub const AT_COMPUTER_MS: u64 = 10_000;
pub const RECENT_MS: u64 = 60_000;
pub const START_WINDOW_MS: u64 = 3_000;

/// One ringing call on this computer.
#[derive(Debug, Clone)]
pub struct Ring {
    pub id: String,
    started_ms: u64,
    at_computer: bool,
    recent: bool,
    /// The source picks among computers (`call_ring_pick` on both sides); its answer once it gave one.
    pub pick_cap: bool,
    pub picked: Option<bool>,
    pub ringing: bool,
    last_claim: Option<(bool, bool)>,
    asked_quiet: bool,
}

/// What to do after a check.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// Send this to the phone (`call_ring_claim`, `call_ring`).
    pub send: Vec<Value>,
    pub start: bool,
    pub stop: bool,
}

impl Ring {
    pub fn new(id: &str, now_ms: u64, pick_cap: bool) -> Ring {
        Ring { id: id.into(), started_ms: now_ms, at_computer: false, recent: false, pick_cap, picked: None, ringing: false, last_claim: None, asked_quiet: false }
    }

    /// Would this computer ring, by its own rules. `input_ms`: ms since the last key or mouse input here (None: not known
    /// or locked).
    pub fn wants(&mut self, mode: Mode, input_ms: Option<u64>, phone: Option<&Presence>, now_ms: u64) -> bool {
        match mode {
            Mode::Always => return true,
            Mode::Never => return false,
            Mode::Smart => {}
        }
        if input_ms.is_some_and(|i| i < AT_COMPUTER_MS) {
            self.at_computer = true;
        }
        if input_ms.is_some_and(|i| i < RECENT_MS) {
            self.recent = true;
        }
        if let Some(p) = phone.filter(|p| p.in_use(now_ms)) {
            // At both: the more recent input wins. A phone that doesn't report taps loses to input here in the last 60 s.
            let computer_wins = match (p.touch, input_ms) {
                (true, Some(i)) => p.idle_now(now_ms).is_none_or(|ph| i < ph),
                (false, Some(i)) => i < RECENT_MS,
                (_, None) => false,
            };
            if !(self.at_computer && computer_wins) {
                return false;
            }
        }
        self.at_computer || self.recent
    }

    /// Checks again (every second while it rings, and on every `call_presence` or `call_ring_pick`).
    pub fn check(&mut self, mode: Mode, input_ms: Option<u64>, phone: Option<&Presence>, now_ms: u64, source_has_ring: bool) -> Step {
        let mut step = Step::default();
        let wants = self.wants(mode, input_ms, phone, now_ms);
        let input10 = input_ms.is_some_and(|i| i < AT_COMPUTER_MS);
        if self.pick_cap && self.last_claim != Some((wants, input10)) {
            self.last_claim = Some((wants, input10));
            let mut claim = json!({"t": "call_ring_claim", "id": self.id, "wants": wants, "near": false});
            if let Some(i) = input_ms {
                claim["input_ms"] = json!(i);
            }
            step.send.push(claim);
        }
        let allowed = !self.pick_cap || self.picked == Some(true);
        let in_window = now_ms.saturating_sub(self.started_ms) < START_WINDOW_MS;
        let ring = wants && allowed && (self.ringing || in_window);
        if ring && !self.ringing {
            self.ringing = true;
            step.start = true;
            if source_has_ring && !self.asked_quiet {
                self.asked_quiet = true;
                step.send.push(json!({"t": "call_ring", "id": self.id, "phone": "silent"}));
            }
        } else if !ring && self.ringing {
            self.ringing = false;
            step.stop = true;
        }
        step
    }

    /// `call_ring_pick` for this call.
    pub fn pick(&mut self, m: &Value) -> bool {
        if m.get("id").and_then(Value::as_str) != Some(self.id.as_str()) {
            return false;
        }
        self.picked = m.get("ring").and_then(Value::as_bool);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(screen: bool, locked: bool, touch: bool, idle: Option<u64>, at: u64) -> Presence {
        Presence { screen, locked, touch, idle_ms: idle, at_ms: at }
    }

    #[test]
    fn rings_at_the_computer_and_asks_the_phone_to_keep_quiet() {
        let mut r = Ring::new("c1", 0, false);
        let s = r.check(Mode::Smart, Some(2_000), None, 100, true);
        assert!(s.start && !s.stop);
        assert_eq!(s.send, vec![json!({"t":"call_ring","id":"c1","phone":"silent"})]);
        // asked once
        assert!(r.check(Mode::Smart, Some(2_000), None, 1_100, true).send.is_empty());
    }

    #[test]
    fn idle_computer_far_phone_stays_quiet() {
        let mut r = Ring::new("c1", 0, false);
        let s = r.check(Mode::Smart, Some(300_000), None, 100, true);
        assert!(!s.start && s.send.is_empty());
        // recent input (no beacon reading) rings
        let mut r = Ring::new("c2", 0, false);
        assert!(r.check(Mode::Smart, Some(30_000), None, 100, true).start);
    }

    #[test]
    fn using_the_phone_quiets_the_computer() {
        let mut r = Ring::new("c1", 0, false);
        assert!(r.check(Mode::Smart, Some(1_000), None, 100, false).start);
        // picked the phone up: touched 500 ms ago, more recent than the computer's 4 s
        let p = phone(true, false, true, Some(500), 1_000);
        let s = r.check(Mode::Smart, Some(4_000), Some(&p), 1_000, false);
        assert!(s.stop);
        // phone in use from the start: no ring
        let mut r = Ring::new("c2", 0, false);
        let p = phone(true, false, true, Some(1_000), 0);
        assert!(!r.check(Mode::Smart, Some(20_000), Some(&p), 100, false).start);
        // a phone without taps loses to input here in the last 60 s
        let mut r = Ring::new("c3", 0, false);
        let p = phone(true, false, false, None, 0);
        assert!(r.check(Mode::Smart, Some(5_000), Some(&p), 100, false).start);
        // a locked phone isn't in use
        assert!(!phone(true, true, true, Some(0), 0).in_use(0));
    }

    #[test]
    fn starts_only_in_the_first_three_seconds() {
        let mut r = Ring::new("c1", 0, false);
        assert!(!r.check(Mode::Smart, Some(300_000), None, 1_000, false).start);
        assert!(!r.check(Mode::Smart, Some(1_000), None, 4_000, false).start);
    }

    #[test]
    fn modes() {
        let mut r = Ring::new("c1", 0, false);
        assert!(r.check(Mode::Always, None, Some(&phone(true, false, true, Some(0), 0)), 100, false).start);
        let mut r = Ring::new("c2", 0, false);
        assert!(!r.check(Mode::Never, Some(0), None, 100, false).start);
        assert_eq!(Mode::from_index(1), Mode::Always);
        assert_eq!(Mode::from_index(9), Mode::Smart);
    }

    #[test]
    fn one_computer_rings_when_picked() {
        let mut r = Ring::new("c1", 0, true);
        let s = r.check(Mode::Smart, Some(1_200), None, 50, true);
        assert!(!s.start);
        assert_eq!(s.send, vec![json!({"t":"call_ring_claim","id":"c1","wants":true,"near":false,"input_ms":1200})]);
        assert!(!r.pick(&json!({"t":"call_ring_pick","id":"other","ring":true})));
        assert!(r.pick(&json!({"t":"call_ring_pick","id":"c1","ring":true})));
        let s = r.check(Mode::Smart, Some(1_300), None, 400, true);
        assert!(s.start && s.send == vec![json!({"t":"call_ring","id":"c1","phone":"silent"})]);
        // the source moves the pick away: stop
        r.pick(&json!({"t":"call_ring_pick","id":"c1","ring":false}));
        assert!(r.check(Mode::Smart, Some(1_400), None, 900, true).stop);
        // input over 10 s ago now: a new claim
        let s = r.check(Mode::Smart, Some(12_000), None, 1_000, true);
        assert_eq!(s.send[0]["input_ms"], json!(12000));
    }

    #[test]
    fn presence_parses() {
        let p = Presence::parse(&json!({"t":"call_presence","screen":true,"locked":false,"touch":true,"idle_ms":2500}), 10).unwrap();
        assert_eq!(p.idle_now(1_010), Some(3_500));
        assert!(p.in_use(1_010));
        assert!(Presence::parse(&json!({"t":"call_state"}), 0).is_none());
    }
}
