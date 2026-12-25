import AppKit
import Combine
import Foundation
@preconcurrency import LocalAuthentication
import Security

/// Hardware-backed P-256 key stored in the Secure Enclave (§16). Access control requires the current biometric set
/// (`.biometryCurrentSet`) and `.privateKeyUsage`, so the Secure Enclave enforces that Touch ID just succeeded before
/// signing `"airbridge-unlock|<reqId>|<nonce>"`. Returns `nil` when Secure Enclave signing is unavailable on the
/// current hardware or build so callers fall back cleanly to unsigned `unlock_request`.
nonisolated enum SecureEnclaveUnlockKey {
    struct Proof: Sendable {
        /// 65-byte uncompressed X9.63 P-256 public key, base64.
        let pk: String
        /// ASN.1 DER ECDSA-SHA256 signature over `"airbridge-unlock|<reqId>|<nonce>"`, base64.
        let sig: String
    }

    private enum SignAttempt {
        case ok(Proof)
        case invalidated
        case unavailable
    }

    private static let tag = Data("com.shazan.AirBridge.unlock.se.p256".utf8)
    private static let domain = "airbridge-unlock"

    /// Sign an unlock proof using an already-biometrically-authenticated `LAContext`.
    /// Must only be called after `evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, ...)` succeeded.
    static func sign(requestId: String, nonce: String, context: LAContext) -> Proof? {
        guard !requestId.isEmpty, !nonce.isEmpty,
              let message = "\(domain)|\(requestId)|\(nonce)".data(using: .utf8) else { return nil }

        // Reuse the biometric evaluation already performed on `context` without ever showing a second prompt.
        context.interactionNotAllowed = true

        let (existing, status) = loadKey(context: context)
        if let key = existing {
            switch signWithKey(key, message: message) {
            case .ok(let proof):
                return proof
            case .invalidated:
                // Enrolled Touch ID fingerprints changed, invalidating the `.biometryCurrentSet` key.
                // Touch ID already succeeded on `context`, so recreate once and sign.
                deleteKey()
                guard createKey(), let fresh = loadKey(context: context).key else { return nil }
                if case .ok(let proof) = signWithKey(fresh, message: message) { return proof }
                return nil
            case .unavailable:
                return nil
            }
        }

        guard status == errSecItemNotFound else { return nil }
        guard createKey(), let fresh = loadKey(context: context).key else { return nil }
        if case .ok(let proof) = signWithKey(fresh, message: message) { return proof }
        return nil
    }

    private static func loadKey(context: LAContext) -> (key: SecKey?, status: OSStatus) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: tag,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecUseDataProtectionKeychain as String: true,
            kSecReturnRef as String: true,
            kSecUseAuthenticationContext as String: context,
        ]
        var out: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &out)
        guard status == errSecSuccess, let ref = out, CFGetTypeID(ref) == SecKeyGetTypeID() else {
            return (nil, status)
        }
        let key = (ref as! SecKey)
        return (key, status)
    }

    private static func createKey() -> Bool {
        var acErr: Unmanaged<CFError>?
        guard let access = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.biometryCurrentSet, .privateKeyUsage],
            &acErr
        ) else { return false }

        let attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecUseDataProtectionKeychain as String: true,
            kSecPrivateKeyAttrs as String: [
                kSecAttrIsPermanent as String: true,
                kSecAttrApplicationTag as String: tag,
                kSecAttrAccessControl as String: access,
            ] as [String: Any],
        ]
        var err: Unmanaged<CFError>?
        return SecKeyCreateRandomKey(attrs as CFDictionary, &err) != nil
    }

    private static func deleteKey() {
        let query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: tag,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecUseDataProtectionKeychain as String: true,
        ]
        SecItemDelete(query as CFDictionary)
    }

    private static func signWithKey(_ key: SecKey, message: Data) -> SignAttempt {
        guard let pub = SecKeyCopyPublicKey(key),
              let pkData = SecKeyCopyExternalRepresentation(pub, nil) as Data?,
              pkData.count == 65, pkData.first == 0x04 else {
            return .unavailable
        }
        var err: Unmanaged<CFError>?
        if let sig = SecKeyCreateSignature(key, .ecdsaSignatureMessageX962SHA256, message as CFData, &err) as Data? {
            return .ok(Proof(pk: pkData.base64EncodedString(), sig: sig.base64EncodedString()))
        }
        if let cfErr = err?.takeRetainedValue() {
            let nsErr = cfErr as Error as NSError
            if nsErr.domain == NSOSStatusErrorDomain {
                let status = OSStatus(nsErr.code)
                if status == errSecAuthFailed || status == errSecItemNotFound || status == errSecInteractionNotAllowed {
                    return .invalidated
                }
            } else if nsErr.domain == LAError.errorDomain {
                let code = LAError.Code(rawValue: nsErr.code)
                if code == .authenticationFailed || code == .notInteractive {
                    return .invalidated
                }
            }
        }
        return .unavailable
    }
}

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
        case badProof              // the phone rejected the Secure Enclave proof (key changed or replay)
        case touchIDFailed(String) // this Mac's Touch ID didn't pass (wet finger, lockout, not set up…)
        case cancelled             // user cancelled or tapped fallback
        case systemCancelled       // system/app cancelled prompt (e.g. focus shift) — no cooldown
        case failed(String)
    }

    private struct PendingUnlock {
        let id: String
        weak var window: NSWindow?
        let done: (Outcome) -> Void
    }

    static let pendingCrossWindow: TimeInterval = 3.5

    @Published private(set) var phones: [String: PhoneLock] = [:]
    @Published private(set) var busy: Set<String> = []
    private var nonces: [String: String] = [:]
    private var waiting: [String: PendingUnlock] = [:]
    private var pendingCrossOffer: [String: (name: String, at: Date)] = [:]
    private var lastCancel: [String: Date] = [:]
    // Anti-lockout: macOS shares one global Touch ID lockout counter across the whole system, so AirBridge backs
    // off after its own failed finger-reads and never auto-prompts its way toward that lockout.
    private var bioFails = 0
    private var backoffUntil = Date.distantPast

    /// Overridable hooks for unit tests so Touch ID flows can be tested deterministically.
    var availabilityCheck: () -> Bool = { PhoneUnlocker.available }
    var now: () -> Date = Date.init
    var evaluateBiometry: (_ context: LAContext, _ reason: String, _ reply: @escaping @Sendable (Bool, Error?) -> Void) -> Void = { ctx, reason, reply in
        ctx.evaluatePolicy(PhoneUnlocker.policy, localizedReason: reason, reply: reply)
    }

    /// Update the backoff from a finished attempt (any path). A failed finger-read stops auto-prompting for a
    /// while (longer after a second one); a success clears it. System/app cancellations never impose a cooldown.
    private func noteOutcome(_ o: Outcome, _ peerId: String) {
        switch o {
        case .opened: bioFails = 0; backoffUntil = .distantPast
        case .cancelled: lastCancel[peerId] = now()
        case .systemCancelled: break
        case .touchIDFailed:
            bioFails += 1
            backoffUntil = now().addingTimeInterval(bioFails >= 2 ? 90 : 20)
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
        case "bad_proof": return .badProof
        case "service_off": return .failed("the phone's accessibility service is off")
        case "replay_failed": return .failed("the phone couldn't enter the lock")
        case let r: return .failed(r ?? "failed")
        }
    }

    /// What to tell the user after a try, or nil when the phone opened (or Touch ID was cancelled).
    static func text(_ o: Outcome, phone: String) -> String? {
        switch o {
        case .opened, .cancelled, .systemCancelled: return nil
        case .notAllowed: return tr("Turn on Unlock with Touch ID in AirBridge on {0}.", phone)
        case .needsEnroll: return tr("Set up {0}'s lock in AirBridge first, under Settings › Unlock with a computer.", phone)
        case .rejected: return tr("{0} didn't accept the lock. If you changed your pattern or PIN, re-enrol it in AirBridge on {1}.", phone, phone)
        case .badProof: return tr("{0} didn't accept this Mac's Touch ID key. If you changed Touch ID, re-enrol your lock or re-pair {1}.", phone, phone)
        case .touchIDFailed(let why): return why
        case .failed(let r): return tr("{0} didn't open: {1}. Try again.", phone, r)
        }
    }

    // MARK: messages (from Session, any queue)

    nonisolated func receive(from peerId: String, type: String, _ m: [String: Any]) {
        Task { @MainActor in
            self.handleMessage(from: peerId, type: type, m)
        }
    }

    func handleMessage(from peerId: String, type: String, _ m: [String: Any]) {
        switch type {
        case "unlock_state":
            let old = self.phones[peerId], new = Self.parse(m)
            self.phones[peerId] = new
            if new.locked, let n = m["nonce"] as? String, !n.isEmpty {
                self.nonces[peerId] = n
            } else {
                self.nonces[peerId] = nil
            }
            let current = self.now()
            if let pending = self.pendingCrossOffer[peerId], current.timeIntervalSince(pending.at) > Self.pendingCrossWindow {
                self.pendingCrossOffer[peerId] = nil
            }
            if new.locked && new.ready, let pending = self.pendingCrossOffer.removeValue(forKey: peerId) {
                self.offerOnCross(peerId: peerId, name: pending.name)
            } else if Self.shouldOfferInPlace(old: old, new: new, cursorOnIt: ControlGate.shared.controlling == peerId) {
                let name = PeerBus.shared.peers().first { $0.id == peerId }?.name ?? Layout.shared.placement(for: peerId)?.name ?? tr("The phone")
                self.offerOnCross(peerId: peerId, name: name)
            }
        case "unlock_result":
            guard let w = self.waiting[peerId], (m["id"] as? String) == w.id else { return }
            self.waiting[peerId] = nil
            self.busy.remove(peerId)
            let o = Self.outcome(m)
            self.noteOutcome(o, peerId)
            self.scheduleRestoreFocus(to: w.window)
            w.done(o)
        default: break
        }
    }

    nonisolated func peersChanged(_ list: [PeerInfo]) {
        let ids = Set(list.map(\.id))
        Task { @MainActor in
            self.prunePeers(keeping: ids)
        }
    }

    func prunePeers(keeping ids: Set<String>) {
        for gone in Set(self.phones.keys).union(self.pendingCrossOffer.keys) where !ids.contains(gone) {
            self.phones[gone] = nil
            self.nonces[gone] = nil
            self.pendingCrossOffer[gone] = nil
            if let w = self.waiting.removeValue(forKey: gone) { self.busy.remove(gone); w.done(.failed("disconnected")) }
        }
    }

    /// Show the "Unlock with Touch ID" action: this Mac can check a fingerprint, the phone is locked and the
    /// feature is on there. (If nothing is enrolled yet, the try still runs and returns `needsEnroll` with guidance.)
    func canOffer(_ peerId: String) -> Bool {
        guard availabilityCheck(), let p = phones[peerId] else { return false }
        return p.locked && p.allowed
    }

    /// The cursor just crossed onto this device (edge-crossing). If it's a locked device set up for unlock, offer
    /// Touch ID right away - no menu - so the user only has to tap the sensor. If the phone's screen was OFF and its
    /// lock state hasn't refreshed yet, remember the crossing briefly so the waking `unlock_state` triggers Touch ID
    /// on the first pass.
    func offerOnCross(peerId: String, name: String) {
        guard unlockOnCross, availabilityCheck(), !busy.contains(peerId) else { return }
        let current = now()
        if current < backoffUntil { return }                                        // backing off after a failed read
        if let c = lastCancel[peerId], current.timeIntervalSince(c) < 4 { return }   // don't nag right after a user cancel
        guard let p = phones[peerId], p.locked, p.ready else {
            pendingCrossOffer[peerId] = (name: name, at: current)
            return
        }
        pendingCrossOffer[peerId] = nil
        unlock(peerId: peerId, phoneName: name) { [weak self] o in
            if let t = Self.text(o, phone: name) { AppModel.shared.notice(t) }
            _ = self
        }
    }

    // MARK: focus restoration

    private static func frontmostVisibleWindow() -> NSWindow? {
        guard let app = NSApp else { return nil }
        if let key = app.keyWindow, key.isVisible { return key }
        return app.orderedWindows.first(where: { $0.isVisible && !($0 is NSPanel) && $0.canBecomeKey })
    }

    private func restoreFocus(to window: NSWindow?) {
        guard let win = window, win.isVisible else { return }
        NSApp?.activate(ignoringOtherApps: true)
        win.makeKeyAndOrderFront(nil)
    }

    private func scheduleRestoreFocus(to window: NSWindow?) {
        guard let window else { return }
        restoreFocus(to: window)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self, weak window] in
            MainActor.assumeIsolated { self?.restoreFocus(to: window) }
        }
    }

    // MARK: unlocking

    /// Touch ID first; only a registered fingerprint lets the request reach the phone.
    func unlock(peerId: String, phoneName: String, done: @escaping (Outcome) -> Void) {
        guard !busy.contains(peerId) else { return }
        if let p = phones[peerId], !p.allowed { done(.notAllowed); return }
        busy.insert(peerId)
        let previousWindow = Self.frontmostVisibleWindow()
        let ctx = LAContext()
        ctx.localizedCancelTitle = tr("Cancel")
        ctx.localizedFallbackTitle = ""   // no "Enter Password" fallback button - fingerprint or nothing
        evaluateBiometry(ctx, "unlock \(phoneName)") { ok, err in
            Task { @MainActor in
                self.scheduleRestoreFocus(to: previousWindow)
                guard ok else {
                    self.busy.remove(peerId)
                    let o = Self.touchIDOutcome(err)
                    self.noteOutcome(o, peerId)
                    done(o)
                    return
                }
                let id = UUID().uuidString
                let nonce = self.nonces[peerId]
                let proof: SecureEnclaveUnlockKey.Proof?
                if let nonce, !nonce.isEmpty {
                    proof = await Self.signProof(requestId: id, nonce: nonce, context: ctx)
                } else {
                    proof = nil
                }
                self.waiting[peerId] = PendingUnlock(id: id, window: previousWindow, done: done)
                var msg: [String: Any] = ["t": "unlock_request", "id": id]
                if let proof {
                    msg["pk"] = proof.pk
                    msg["sig"] = proof.sig
                }
                guard PeerBus.shared.send(to: peerId, msg) else {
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

    private nonisolated static func signProof(requestId: String, nonce: String, context: LAContext) async -> SecureEnclaveUnlockKey.Proof? {
        await withCheckedContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                cont.resume(returning: SecureEnclaveUnlockKey.sign(requestId: requestId, nonce: nonce, context: context))
            }
        }
    }

    /// Turn a Touch ID failure into a message the user can act on - the wet-finger case especially.
    nonisolated static func touchIDOutcome(_ err: Error?) -> Outcome {
        guard let code = (err as? LAError)?.code else { return .touchIDFailed(tr("Touch ID failed. Try again.")) }
        switch code {
        case .userCancel, .userFallback: return .cancelled
        case .appCancel, .systemCancel: return .systemCancelled
        case .authenticationFailed:
            return .touchIDFailed(tr("Touch ID didn't recognise your fingerprint. A wet or dirty finger can do that. Try again."))
        case .biometryLockout:
            return .touchIDFailed(tr("Too many Touch ID tries. Unlock this Mac with your password once, then try again."))
        case .biometryNotEnrolled, .biometryNotAvailable, .passcodeNotSet:
            return .touchIDFailed(tr("Set up Touch ID on this Mac to use this."))
        default:
            return .touchIDFailed(tr("Touch ID failed. Try again."))
        }
    }

    /// Debug (airbridge://debug/unlock_state): what the Mac knows.
    func debugState() -> String {
        "available=\(Self.available)\nphones=\(phones)\nbusy=\(busy)\nwaiting=\(Array(waiting.keys))\n"
    }
}
