import Combine
import Foundation
import LocalAuthentication

/// Unlock with Touch ID (docs/protocol.md §16). After this Mac checks its owner's *fingerprint* - Touch ID only, no
/// password fallback and no Apple Watch - it asks the phone to open. The phone then replays the lock the user
/// enrolled in AirBridge (a pattern, PIN or password) onto its real lock screen. No credential is stored, sent or
/// typed on this side; the Mac only vouches that a registered fingerprint just matched.
///
/// Touch ID only means a finger that isn't enrolled on this Mac simply fails here, so nothing is ever sent for it.
@MainActor final class PhoneUnlocker: ObservableObject {
    static let shared = PhoneUnlocker()
    static let cap = "unlock_source"
    static let targetCap = "unlock_target"

    /// Touch ID only - never `.deviceOwnerAuthentication` (that would allow the Mac password) and never the
    /// `…WithBiometricsOrCompanion` variant (that would allow an Apple Watch). A registered fingerprint, or nothing.
    nonisolated static let policy: LAPolicy = .deviceOwnerAuthenticationWithBiometrics

    struct PhoneLock: Equatable {
        var locked = false
        /// The phone's "Unlock with Touch ID" switch is on.
        var allowed = false
        /// The user has enrolled their lock (pattern/PIN/password) in AirBridge on the phone.
        var enrolled = false
        /// Set up to open: allowed and (enrolled or not a secure lock).
        var ready = false
        /// Which lock: "app" (an app lock in front), "screen" (the lock screen, lit), "off" (the screen is dark);
        /// nil from phones that don't say.
        var what: String? = nil

        /// Something to open in front of someone using the phone right now (not a screen that just went dark).
        var openable: Bool { locked && ready && (what == "app" || what == "screen") }
    }

    enum Outcome: Equatable {
        case opened
        case notAllowed            // feature off on the phone
        case needsEnroll           // feature on, but no lock enrolled in AirBridge on the phone
        case rejected              // the phone entered the credential but the lock refused it (lock changed?)
        case touchIDFailed(String) // this Mac's Touch ID didn't pass (wet finger, lockout, not set up…)
        case cancelled
        case failed(String)
    }

    @Published private(set) var phones: [String: PhoneLock] = [:]
    @Published private(set) var busy: Set<String> = []
    private var waiting: [String: (id: String, done: (Outcome) -> Void)] = [:]
    private var lastCancel: [String: Date] = [:]
    // Anti-lockout: macOS shares one global Touch ID lockout counter across the whole system, so AirBridge backs
    // off after its own failed finger-reads and never auto-prompts its way toward that lockout.
    private var bioFails = 0
    private var backoffUntil = Date.distantPast

    /// Update the backoff from a finished attempt (any path). A failed finger-read stops auto-prompting for a
    /// while (longer after a second one); a success clears it.
    private func noteOutcome(_ o: Outcome, _ peerId: String) {
        switch o {
        case .opened: bioFails = 0; backoffUntil = .distantPast
        case .cancelled: lastCancel[peerId] = Date()
        case .touchIDFailed:
            bioFails += 1
            backoffUntil = Date().addingTimeInterval(bioFails >= 2 ? 90 : 20)
        default: break
        }
    }
    /// "Unlock when my cursor crosses to a locked device" - the no-menu path. On by default.
    static let crossKey = "UnlockOnCross"
    var unlockOnCross: Bool {
        get { UserDefaults.standard.object(forKey: Self.crossKey) == nil ? true : UserDefaults.standard.bool(forKey: Self.crossKey) }
        set { UserDefaults.standard.set(newValue, forKey: Self.crossKey) }
    }

    /// This Mac has Touch ID set up and a fingerprint enrolled. A *temporary* biometry lockout (too many failed
    /// tries) still counts as set up - otherwise one lockout would make the whole feature, and the phone's
    /// registration, disappear until reconnect; instead the unlock attempt reports the lockout and how to clear it.
    nonisolated static var available: Bool {
        var err: NSError?
        if LAContext().canEvaluatePolicy(policy, error: &err) { return true }
        return (err as? LAError)?.code == .biometryLockout
    }

    nonisolated static func parse(_ m: [String: Any]) -> PhoneLock {
        PhoneLock(locked: m["locked"] as? Bool ?? false,
                  allowed: m["allowed"] as? Bool ?? false,
                  enrolled: m["enrolled"] as? Bool ?? false,
                  ready: m["ready"] as? Bool ?? false,
                  what: m["what"] as? String)
    }

    /// The phone's lock changed while this Mac's cursor is on it: an app lock just came up (or the lit lock screen).
    /// Offer Touch ID then, as on crossing, so opening a locked app needs no trip out and back in.
    nonisolated static func shouldOfferInPlace(old: PhoneLock?, new: PhoneLock, cursorOnIt: Bool) -> Bool {
        cursorOnIt && new.openable && (old?.openable != true || old?.what != new.what)
    }

    nonisolated static func outcome(_ m: [String: Any]) -> Outcome {
        if m["ok"] as? Bool == true { return .opened }
        switch m["reason"] as? String {
        case "not_allowed": return .notAllowed
        case "needs_enroll", "needs_enroll_app": return .needsEnroll
        case "rejected": return .rejected
        case "service_off": return .failed("the phone's accessibility service is off")
        case "replay_failed": return .failed("the phone couldn't enter the lock")
        case let r: return .failed(r ?? "failed")
        }
    }

    /// What to tell the user after a try, or nil when the phone opened (or the user cancelled Touch ID).
    static func text(_ o: Outcome, phone: String) -> String? {
        switch o {
        case .opened, .cancelled: return nil
        case .notAllowed: return tr("Turn on Unlock with Touch ID in AirBridge on {0}.", phone)
        case .needsEnroll: return tr("Set up {0}'s lock in AirBridge first, under Settings › Unlock with a computer.", phone)
        case .rejected: return tr("{0} didn't accept the lock. If you changed your pattern or PIN, re-enrol it in AirBridge on {1}.", phone, phone)
        case .touchIDFailed(let why): return why
        case .failed(let r): return tr("{0} didn't open: {1}. Try again.", phone, r)
        }
    }

    // MARK: messages (from Session, any queue)

    nonisolated func receive(from peerId: String, type: String, _ m: [String: Any]) {
        Task { @MainActor in
            switch type {
            case "unlock_state":
                let old = self.phones[peerId], new = Self.parse(m)
                self.phones[peerId] = new
                if Self.shouldOfferInPlace(old: old, new: new, cursorOnIt: ControlGate.shared.controlling == peerId) {
                    let name = PeerManager.shared.peers().first { $0.id == peerId }?.name ?? Layout.shared.placement(for: peerId)?.name ?? tr("The phone")
                    self.offerOnCross(peerId: peerId, name: name)
                }
            case "unlock_result":
                guard let w = self.waiting[peerId], (m["id"] as? String) == w.id else { return }
                self.waiting[peerId] = nil
                self.busy.remove(peerId)
                let o = Self.outcome(m)
                self.noteOutcome(o, peerId)
                w.done(o)
            default: break
            }
        }
    }

    nonisolated func peersChanged(_ list: [PeerInfo]) {
        let ids = Set(list.map(\.id))
        Task { @MainActor in
            for gone in self.phones.keys where !ids.contains(gone) {
                self.phones[gone] = nil
                if let w = self.waiting.removeValue(forKey: gone) { self.busy.remove(gone); w.done(.failed("disconnected")) }
            }
        }
    }

    /// Show the "Unlock with Touch ID" action: this Mac can check a fingerprint, the phone is locked and the
    /// feature is on there. (If nothing is enrolled yet, the try still runs and returns `needsEnroll` with guidance.)
    func canOffer(_ peerId: String) -> Bool {
        guard Self.available, let p = phones[peerId] else { return false }
        return p.locked && p.allowed
    }

    /// The cursor just crossed onto this device (edge-crossing). If it's a locked device set up for unlock, offer
    /// Touch ID right away - no menu - so the user only has to tap the sensor. The phone itself decides whether that
    /// opens its lock screen or an app lock, from what's on screen. Does nothing for an unlocked or not-ready device.
    func offerOnCross(peerId: String, name: String) {
        guard unlockOnCross, Self.available, let p = phones[peerId], p.locked, p.ready, !busy.contains(peerId) else { return }
        if Date() < backoffUntil { return }                                        // backing off after a failed read
        if let c = lastCancel[peerId], Date().timeIntervalSince(c) < 4 { return }   // don't nag right after a cancel
        unlock(peerId: peerId, phoneName: name) { [weak self] o in
            if let t = Self.text(o, phone: name) { AppModel.shared.notice(t) }
            _ = self
        }
    }

    // MARK: unlocking

    /// Touch ID first; only a registered fingerprint lets the request reach the phone.
    func unlock(peerId: String, phoneName: String, done: @escaping (Outcome) -> Void) {
        guard !busy.contains(peerId) else { return }
        if let p = phones[peerId], !p.allowed { done(.notAllowed); return }
        busy.insert(peerId)
        let ctx = LAContext()
        ctx.localizedCancelTitle = tr("Cancel")
        ctx.localizedFallbackTitle = ""   // no "Enter Password" fallback button - fingerprint or nothing
        ctx.evaluatePolicy(Self.policy, localizedReason: "unlock \(phoneName)") { ok, err in
            Task { @MainActor in
                guard ok else {
                    self.busy.remove(peerId)
                    let o = Self.touchIDOutcome(err)
                    self.noteOutcome(o, peerId)
                    done(o)
                    return
                }
                let id = UUID().uuidString
                self.waiting[peerId] = (id, done)
                guard PeerManager.shared.send(to: peerId, ["t": "unlock_request", "id": id]) else {
                    self.waiting[peerId] = nil; self.busy.remove(peerId); done(.failed("the phone is offline")); return
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 12) {
                    MainActor.assumeIsolated {
                        guard self.waiting[peerId]?.id == id else { return }
                        self.waiting[peerId] = nil; self.busy.remove(peerId); done(.failed("no answer"))
                    }
                }
            }
        }
    }

    /// Turn a Touch ID failure into a message the user can act on - the wet-finger case especially.
    private nonisolated static func touchIDOutcome(_ err: Error?) -> Outcome {
        guard let code = (err as? LAError)?.code else { return .touchIDFailed(tr("Touch ID failed. Try again.")) }
        switch code {
        case .userCancel, .appCancel, .systemCancel: return .cancelled
        case .authenticationFailed:
            return .touchIDFailed(tr("Touch ID didn't recognise your fingerprint. A wet or dirty finger can do that. Try again."))
        case .biometryLockout:
            return .touchIDFailed(tr("Too many Touch ID tries. Unlock this Mac with your password once, then try again."))
        case .biometryNotEnrolled, .biometryNotAvailable, .passcodeNotSet:
            return .touchIDFailed(tr("Set up Touch ID on this Mac to use this."))
        case .userFallback:
            return .cancelled
        default:
            return .touchIDFailed(tr("Touch ID failed. Try again."))
        }
    }

    /// Debug (airbridge://debug/unlock_state): what the Mac knows.
    func debugState() -> String {
        "available=\(Self.available)\nphones=\(phones)\nbusy=\(busy)\nwaiting=\(Array(waiting.keys))\n"
    }
}
