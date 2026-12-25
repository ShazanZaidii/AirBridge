//! Unlocking a phone with this computer's fingerprint (protocol.md §16): pure state machine, wire parsing,
//! request building, cancel cooldown, biometric failure backoff, and in-place app-lock/lit-screen detection.

use protocol::message::{msg, Read};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Do not auto-prompt again for this long after the user cancelled a fingerprint check.
pub const CANCEL_COOLDOWN_MS: u64 = 4_000;
/// Backoff after a first failed fingerprint read (prevents pushing the reader into lockout).
pub const FIRST_FAIL_BACKOFF_MS: u64 = 20_000;
/// Backoff after two or more consecutive failed fingerprint reads.
pub const REPEAT_FAIL_BACKOFF_MS: u64 = 90_000;
/// How long to wait for `unlock_result` after sending `unlock_request`.
pub const REQUEST_TIMEOUT_MS: u64 = 12_000;

/// What a phone reports in `unlock_state` (§16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhoneLockState {
    pub locked: bool,
    /// The phone's "Unlock with a computer" switch is on.
    pub allowed: bool,
    /// A credential is enrolled on the phone for whatever is locked now.
    pub enrolled: bool,
    /// `allowed` and the phone can open the current lock (enrolled or non-secure lock).
    pub ready: bool,
    /// Which lock is showing: `"app"`, `"screen"`, `"off"`/`"dark"`, or `None`.
    pub what: Option<String>,
}

impl PhoneLockState {
    /// Parses an `unlock_state` message; returns `None` for other message types.
    pub fn parse(m: &Value) -> Option<PhoneLockState> {
        if m.t() != Some("unlock_state") {
            return None;
        }
        let allowed = m.b("allowed").or_else(|| m.b("enabled")).unwrap_or(false);
        Some(PhoneLockState {
            locked: m.b("locked").unwrap_or(false),
            allowed,
            enrolled: m.b("enrolled").unwrap_or(false),
            ready: m.b("ready").unwrap_or(false),
            what: m.s("what").filter(|s| !s.is_empty()).map(str::to_string),
        })
    }

    /// True when the phone explicitly reports a dark/off screen.
    pub fn is_dark(&self) -> bool {
        matches!(self.what.as_deref(), Some("off") | Some("dark"))
    }

    /// Something to open in front of someone actively using the phone right now (app lock or lit lock screen, never dark).
    pub fn openable(&self) -> bool {
        self.locked && self.ready && matches!(self.what.as_deref(), Some("app") | Some("screen"))
    }
}

/// Outcome of an unlock attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockOutcome {
    Opened,
    NotAllowed,
    NeedsEnroll,
    Rejected,
    BiometricFailed(String),
    Cancelled,
    Failed(String),
}

impl UnlockOutcome {
    /// Parses an `unlock_result` message, returning `(request_id, outcome)`.
    pub fn parse_result(m: &Value) -> Option<(String, UnlockOutcome)> {
        if m.t() != Some("unlock_result") {
            return None;
        }
        let id = m.s("id").filter(|s| !s.is_empty())?.to_string();
        if m.b("ok") == Some(true) {
            return Some((id, UnlockOutcome::Opened));
        }
        let out = match m.s("reason") {
            Some("not_allowed") => UnlockOutcome::NotAllowed,
            Some("needs_enroll") | Some("needs_enroll_app") => UnlockOutcome::NeedsEnroll,
            Some("rejected") => UnlockOutcome::Rejected,
            Some("service_off") => UnlockOutcome::Failed("the phone's accessibility service is off".into()),
            Some("replay_failed") => UnlockOutcome::Failed("the phone couldn't enter the lock".into()),
            Some(r) if !r.is_empty() => UnlockOutcome::Failed(r.into()),
            _ => UnlockOutcome::Failed("failed".into()),
        };
        Some((id, out))
    }

    /// User-facing explanation after an attempt, or `None` when the phone opened or the user cancelled.
    pub fn text(&self, phone: &str) -> Option<String> {
        match self {
            UnlockOutcome::Opened | UnlockOutcome::Cancelled => None,
            UnlockOutcome::NotAllowed => Some(format!("Turn on Unlock with a computer in AirBridge on {phone}.")),
            UnlockOutcome::NeedsEnroll => Some(format!("Set up {phone}'s lock in AirBridge first, under Settings › Unlock with a computer.")),
            UnlockOutcome::Rejected => Some(format!("{phone} didn't accept the lock. If you changed your pattern or PIN, re-enrol it in AirBridge on {phone}.")),
            UnlockOutcome::BiometricFailed(why) => Some(why.clone()),
            UnlockOutcome::Failed(why) => Some(format!("{phone} didn't open: {why}. Try again.")),
        }
    }
}

/// Builds a §16 `unlock_request` message.
pub fn build_request(id: &str) -> Value {
    msg("unlock_request").str("id", id).build()
}

/// Pure §16 state machine: tracks per-peer lock states, in-flight attempts, 4 s cancel cooldown,
/// and 20 s / 90 s biometric failure backoff.
#[derive(Debug, Default)]
pub struct UnlockDecision {
    phones: HashMap<String, PhoneLockState>,
    busy: HashSet<String>,
    waiting: HashMap<String, String>,
    last_cancel: HashMap<String, u64>,
    bio_fails: u32,
    backoff_until: u64,
}

impl UnlockDecision {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state_of(&self, peer: &str) -> Option<&PhoneLockState> {
        self.phones.get(peer)
    }

    pub fn is_busy(&self, peer: &str) -> bool {
        self.busy.contains(peer)
    }

    /// Updates a peer's `PhoneLockState` from an incoming `unlock_state` message, returning `(old, new)`.
    pub fn on_unlock_state(&mut self, peer: &str, m: &Value) -> Option<(Option<PhoneLockState>, PhoneLockState)> {
        let next = PhoneLockState::parse(m)?;
        let old = self.phones.insert(peer.to_string(), next.clone());
        Some((old, next))
    }

    /// Pure transition check: an app lock or lit lock screen just appeared while the cursor or mirror window is on it.
    /// Never fires for a dark/off screen.
    pub fn is_in_place_trigger(old: Option<&PhoneLockState>, new: &PhoneLockState, active_on_phone: bool) -> bool {
        active_on_phone && new.openable() && old.is_none_or(|o| !o.openable() || o.what != new.what)
    }

    /// Manual unlock button / menu action is available when this computer has an enrolled fingerprint,
    /// the phone is locked, and the feature is allowed on the phone.
    pub fn can_unlock(&self, peer: &str, fprint_available: bool) -> bool {
        fprint_available && self.phones.get(peer).is_some_and(|p| p.locked && p.allowed)
    }

    /// Whether to auto-offer fingerprint unlock on edge cross (or mirror activation):
    /// respects `unlock_on_cross`, `fprint_available`, phone lock readiness, never on dark screen,
    /// in-flight guard, 4 s cancel cooldown, and 20 s / 90 s failure backoff.
    pub fn should_offer_on_cross(&self, peer: &str, fprint_available: bool, unlock_on_cross: bool, now_ms: u64) -> bool {
        if !unlock_on_cross || !fprint_available {
            return false;
        }
        let Some(p) = self.phones.get(peer) else { return false };
        if !p.locked || !p.ready || p.is_dark() {
            return false;
        }
        if self.busy.contains(peer) {
            return false;
        }
        if now_ms < self.backoff_until {
            return false;
        }
        if self.last_cancel.get(peer).is_some_and(|&t| now_ms.saturating_sub(t) < CANCEL_COOLDOWN_MS) {
            return false;
        }
        true
    }

    /// Combined check for an automatic in-place prompt when `unlock_state` updates while the cursor or mirror is active.
    pub fn should_offer_in_place(
        &self,
        peer: &str,
        old: Option<&PhoneLockState>,
        new: &PhoneLockState,
        active_on_phone: bool,
        fprint_available: bool,
        unlock_on_cross: bool,
        now_ms: u64,
    ) -> bool {
        Self::is_in_place_trigger(old, new, active_on_phone)
            && self.should_offer_on_cross(peer, fprint_available, unlock_on_cross, now_ms)
    }

    /// Starts an unlock attempt. Returns `Ok(())` if proceeding to fingerprint verification,
    /// `Err(None)` if already busy, or `Err(Some(NotAllowed))` if disabled on the phone.
    pub fn begin_unlock(&mut self, peer: &str) -> Result<(), Option<UnlockOutcome>> {
        if self.busy.contains(peer) {
            return Err(None);
        }
        if self.phones.get(peer).is_some_and(|p| !p.allowed) {
            return Err(Some(UnlockOutcome::NotAllowed));
        }
        self.busy.insert(peer.to_string());
        Ok(())
    }

    /// Records the in-flight `unlock_request` id after local fingerprint verification succeeded.
    pub fn register_request(&mut self, peer: &str, req_id: &str) -> Value {
        self.waiting.insert(peer.to_string(), req_id.to_string());
        build_request(req_id)
    }

    /// Completes an attempt that ended before `unlock_request` could be sent (biometric failure, cancel, or offline).
    pub fn complete_before_send(&mut self, peer: &str, outcome: &UnlockOutcome, now_ms: u64) {
        self.waiting.remove(peer);
        self.busy.remove(peer);
        self.note_outcome(outcome, peer, now_ms);
    }

    /// Matches an incoming `unlock_result` against the pending request id and updates cooldown/backoff.
    pub fn on_unlock_result(&mut self, peer: &str, m: &Value, now_ms: u64) -> Option<UnlockOutcome> {
        let (id, outcome) = UnlockOutcome::parse_result(m)?;
        if self.waiting.get(peer).map(String::as_str) != Some(id.as_str()) {
            return None;
        }
        self.waiting.remove(peer);
        self.busy.remove(peer);
        self.note_outcome(&outcome, peer, now_ms);
        Some(outcome)
    }

    /// Expires a pending request if it is still waiting on `req_id`.
    pub fn on_timeout(&mut self, peer: &str, req_id: &str) -> Option<UnlockOutcome> {
        if self.waiting.get(peer).map(String::as_str) != Some(req_id) {
            return None;
        }
        self.waiting.remove(peer);
        self.busy.remove(peer);
        Some(UnlockOutcome::Failed("no answer".into()))
    }

    /// Clears state for a disconnected peer. Returns true if an in-flight request was waiting for it.
    pub fn on_peer_disconnected(&mut self, peer: &str) -> bool {
        self.phones.remove(peer);
        self.busy.remove(peer);
        self.last_cancel.remove(peer);
        self.waiting.remove(peer).is_some()
    }

    fn note_outcome(&mut self, outcome: &UnlockOutcome, peer: &str, now_ms: u64) {
        match outcome {
            UnlockOutcome::Opened => {
                self.bio_fails = 0;
                self.backoff_until = 0;
            }
            UnlockOutcome::Cancelled => {
                self.last_cancel.insert(peer.to_string(), now_ms);
            }
            UnlockOutcome::BiometricFailed(_) => {
                self.bio_fails = self.bio_fails.saturating_add(1);
                let delay = if self.bio_fails >= 2 { REPEAT_FAIL_BACKOFF_MS } else { FIRST_FAIL_BACKOFF_MS };
                self.backoff_until = now_ms.saturating_add(delay);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_unlock_state_and_result_and_builds_request() {
        let screen = PhoneLockState::parse(&json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen"
        })).unwrap();
        assert!(screen.openable() && !screen.is_dark());

        let app = PhoneLockState::parse(&json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "app"
        })).unwrap();
        assert!(app.openable() && !app.is_dark());

        let off = PhoneLockState::parse(&json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "off"
        })).unwrap();
        assert!(!off.openable() && off.is_dark());

        let dark = PhoneLockState::parse(&json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "dark"
        })).unwrap();
        assert!(!dark.openable() && dark.is_dark());

        let alias = PhoneLockState::parse(&json!({
            "t": "unlock_state", "locked": true, "enabled": true, "ready": true, "what": "screen"
        })).unwrap();
        assert!(alias.allowed && alias.openable());

        assert_eq!(PhoneLockState::parse(&json!({"t": "ping"})), None);

        assert_eq!(build_request("req-1"), json!({"t": "unlock_request", "id": "req-1"}));

        assert_eq!(UnlockOutcome::parse_result(&json!({"t": "unlock_result", "id": "1", "ok": true})), Some(("1".into(), UnlockOutcome::Opened)));
        assert_eq!(UnlockOutcome::parse_result(&json!({"t": "unlock_result", "id": "2", "ok": false, "reason": "not_allowed"})), Some(("2".into(), UnlockOutcome::NotAllowed)));
        assert_eq!(UnlockOutcome::parse_result(&json!({"t": "unlock_result", "id": "3", "ok": false, "reason": "needs_enroll_app"})), Some(("3".into(), UnlockOutcome::NeedsEnroll)));
        assert_eq!(UnlockOutcome::parse_result(&json!({"t": "unlock_result", "id": "4", "ok": false, "reason": "rejected"})), Some(("4".into(), UnlockOutcome::Rejected)));
        assert_eq!(
            UnlockOutcome::parse_result(&json!({"t": "unlock_result", "id": "5", "ok": false, "reason": "service_off"})),
            Some(("5".into(), UnlockOutcome::Failed("the phone's accessibility service is off".into())))
        );
    }

    #[test]
    fn never_auto_prompts_on_dark_screen_and_triggers_in_place_on_app_or_lit_screen() {
        let mut d = UnlockDecision::new();
        let (_, dark) = d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "off"
        })).unwrap();
        assert!(!d.should_offer_on_cross("p1", true, true, 10_000), "never auto-prompt on dark screen");
        assert!(!d.should_offer_in_place("p1", None, &dark, true, true, true, 10_000), "never in-place on dark screen");
        // Manual unlock button still allowed if locked && allowed.
        assert!(d.can_unlock("p1", true));
        assert!(!d.can_unlock("p1", false));

        // Transition from dark -> lit lock screen while cursor/mirror is active -> prompt!
        let (old, lit) = d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen"
        })).unwrap();
        assert!(d.should_offer_in_place("p1", old.as_ref(), &lit, true, true, true, 11_000));
        assert!(!d.should_offer_in_place("p1", old.as_ref(), &lit, false, true, true, 11_000), "only when active on phone");

        // Repeated identical lit-screen heartbeat does not re-prompt.
        let (old2, lit2) = d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen"
        })).unwrap();
        assert!(!d.should_offer_in_place("p1", old2.as_ref(), &lit2, true, true, true, 14_000));

        // Transition from lit screen -> app lock triggers in-place prompt.
        let (old3, app) = d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "app"
        })).unwrap();
        assert!(d.should_offer_in_place("p1", old3.as_ref(), &app, true, true, true, 15_000));
    }

    #[test]
    fn cancel_cooldown_and_exponential_failure_backoff_reset_on_success() {
        let mut d = UnlockDecision::new();
        d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen"
        }));

        // Respects unlock_on_cross setting.
        assert!(!d.should_offer_on_cross("p1", true, false, 10_000));
        assert!(d.should_offer_on_cross("p1", true, true, 10_000));

        // 4 s cancel cooldown.
        assert!(d.begin_unlock("p1").is_ok());
        assert!(!d.should_offer_on_cross("p1", true, true, 10_100), "busy blocks concurrent prompt");
        d.complete_before_send("p1", &UnlockOutcome::Cancelled, 10_500);
        assert!(!d.should_offer_on_cross("p1", true, true, 14_499));
        assert!(d.should_offer_on_cross("p1", true, true, 14_500));

        // 20 s backoff after 1st biometric failure.
        assert!(d.begin_unlock("p1").is_ok());
        d.complete_before_send("p1", &UnlockOutcome::BiometricFailed("no match".into()), 20_000);
        assert!(!d.should_offer_on_cross("p1", true, true, 39_999));
        assert!(d.should_offer_on_cross("p1", true, true, 40_000));

        // 90 s backoff after 2nd consecutive biometric failure.
        assert!(d.begin_unlock("p1").is_ok());
        d.complete_before_send("p1", &UnlockOutcome::BiometricFailed("no match".into()), 40_000);
        assert!(!d.should_offer_on_cross("p1", true, true, 129_999));
        assert!(d.should_offer_on_cross("p1", true, true, 130_000));

        // Successful unlock clears backoff counter.
        assert!(d.begin_unlock("p1").is_ok());
        let req = d.register_request("p1", "req-ok");
        assert_eq!(req, json!({"t": "unlock_request", "id": "req-ok"}));
        // Mismatched id ignored.
        assert_eq!(d.on_unlock_result("p1", &json!({"t": "unlock_result", "id": "wrong", "ok": true}), 131_000), None);
        assert!(d.is_busy("p1"));
        assert_eq!(d.on_unlock_result("p1", &json!({"t": "unlock_result", "id": "req-ok", "ok": true}), 131_000), Some(UnlockOutcome::Opened));
        assert!(!d.is_busy("p1"));

        // Next failure starts back at 20 s, not 90 s.
        assert!(d.begin_unlock("p1").is_ok());
        d.complete_before_send("p1", &UnlockOutcome::BiometricFailed("no match".into()), 140_000);
        assert!(d.should_offer_on_cross("p1", true, true, 160_000));
    }

    #[test]
    fn disconnect_and_timeout_clear_pending_state() {
        let mut d = UnlockDecision::new();
        d.on_unlock_state("p1", &json!({
            "t": "unlock_state", "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen"
        }));
        assert!(d.begin_unlock("p1").is_ok());
        d.register_request("p1", "r1");
        assert_eq!(d.on_timeout("p1", "other"), None);
        assert!(matches!(d.on_timeout("p1", "r1"), Some(UnlockOutcome::Failed(_))));
        assert!(!d.is_busy("p1"));

        assert!(d.begin_unlock("p1").is_ok());
        d.register_request("p1", "r2");
        assert!(d.on_peer_disconnected("p1"));
        assert!(!d.is_busy("p1"));
        assert!(!d.can_unlock("p1", true));
    }
}
