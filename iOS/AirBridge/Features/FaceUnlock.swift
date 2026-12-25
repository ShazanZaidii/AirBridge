import Foundation
import UIKit
@preconcurrency import LocalAuthentication
import Observation
import Security

/// Hardware-backed P-256 key stored in the Secure Enclave (§16). Access control requires the current biometric set
/// (`.biometryCurrentSet`) and `.privateKeyUsage`, so the Secure Enclave enforces that Face ID / Touch ID just
/// succeeded before signing `"airbridge-unlock|<reqId>|<nonce>"`. Falls back cleanly to `nil` where Secure Enclave
/// signing is unavailable (e.g. Simulator).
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

        // Reuse the biometric evaluation already performed on `context` without showing a second prompt.
        context.interactionNotAllowed = true

        let (existing, status) = loadKey(context: context)
        if let key = existing {
            switch signWithKey(key, message: message) {
            case .ok(let proof):
                return proof
            case .invalidated:
                // Enrolled Face ID / Touch ID changed, invalidating the `.biometryCurrentSet` key.
                // Biometrics already succeeded on `context`, so recreate once and sign.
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

/// Unlock an Android phone with this iPhone's Face ID or Touch ID (§16), like a Mac's Touch ID: after a match this
/// iPhone only asks the phone to open, and the phone enters the lock its owner enrolled there. No code is stored, sent
/// or seen here. Biometrics only: the passcode is never accepted in their place.
@MainActor @Observable final class FaceUnlock {
    static let shared = FaceUnlock()

    struct PhoneLock: Equatable {
        var locked = false, allowed = false, enrolled = false, ready = false
        /// "app" (an app lock in front), "screen" (the lock screen, lit), "off" (dark); nil from phones that don't say.
        var what: String? = nil
        /// Something to open in front of someone using the phone right now.
        var openable: Bool { locked && ready && (what == "app" || what == "screen") }
    }

    private var lastCancel: [String: Date] = [:]

    /// An app lock (or the lit lock screen) just came up on the phone whose screen is on show here: offer Face ID
    /// then, so opening a locked app from this iPhone needs no trip back to the list.
    nonisolated static func shouldOfferInPlace(old: PhoneLock?, new: PhoneLock, viewing: Bool) -> Bool {
        viewing && new.openable && (old?.openable != true || old?.what != new.what)
    }

    private(set) var phones: [String: PhoneLock] = [:]
    private(set) var busy: Set<String> = []
    private var nonces: [String: String] = [:]
    private var waiting: [String: (id: String, name: String)] = [:]

    nonisolated static var available: Bool {
        var err: NSError?
        if LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err) { return true }
        return (err as? LAError)?.code == .biometryLockout
    }

    /// "Face ID", "Touch ID", as this iPhone has it.
    static var label: String {
        let c = LAContext()
        _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        return c.biometryType == .touchID ? tr("Touch ID") : tr("Face ID")
    }

    func canOffer(_ id: String) -> Bool { Self.available && phones[id].map { $0.locked && $0.allowed } == true }

    func unlock(_ id: String, name: String) {
        guard !busy.contains(id) else { return }
        guard phones[id]?.allowed == true else { AppModel.shared.notice(tr("Turn on unlocking in AirBridge on {0} first", name)); return }
        busy.insert(id)
        let ctx = LAContext()
        ctx.localizedFallbackTitle = ""
        Task {
            do {
                try await ctx.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: tr("Unlock {0}", name))
            } catch {
                busy.remove(id)
                switch (error as? LAError)?.code {
                case .userCancel, .appCancel, .systemCancel: lastCancel[id] = Date()
                case .biometryLockout: AppModel.shared.notice(tr("Too many tries. Lock and unlock this iPhone once, then try again."))
                default: AppModel.shared.notice(tr("{0} didn't recognise you", Self.label))
                }
                return
            }
            let req = UUID().uuidString
            let nonce = nonces[id]
            let proof: SecureEnclaveUnlockKey.Proof?
            if let nonce, !nonce.isEmpty {
                proof = await Self.signProof(requestId: req, nonce: nonce, context: ctx)
            } else {
                proof = nil
            }
            waiting[id] = (req, name)
            var msg: [String: Any] = ["t": "unlock_request", "id": req]
            if let proof {
                msg["pk"] = proof.pk
                msg["sig"] = proof.sig
            }
            guard PeerManager.shared.send(to: id, msg) else { end(id, tr("{0} is offline", name)); return }
            try? await Task.sleep(for: .seconds(12))
            if waiting[id]?.id == req { end(id, tr("{0} didn't answer", name)) }
        }
    }

    private nonisolated static func signProof(requestId: String, nonce: String, context: LAContext) async -> SecureEnclaveUnlockKey.Proof? {
        await withCheckedContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                cont.resume(returning: SecureEnclaveUnlockKey.sign(requestId: requestId, nonce: nonce, context: context))
            }
        }
    }

    private func end(_ id: String, _ text: String) { waiting[id] = nil; busy.remove(id); AppModel.shared.notice(text) }

    func receive(_ id: String, _ t: String, _ m: [String: Any], name: String = "") {
        if t == "unlock_state" {
            let old = phones[id]
            let new = PhoneLock(locked: m.bool("locked") ?? false, allowed: m.bool("allowed") ?? false,
                                enrolled: m.bool("enrolled") ?? false, ready: m.bool("ready") ?? false, what: m.str("what"))
            phones[id] = new
            if new.locked, let n = m.str("nonce"), !n.isEmpty {
                nonces[id] = n
            } else {
                nonces[id] = nil
            }
            let viewing = RemoteHub.shared.screen?.peerId == id && UIApplication.shared.applicationState == .active
            if Self.shouldOfferInPlace(old: old, new: new, viewing: viewing), Self.available, !busy.contains(id),
               Date().timeIntervalSince(lastCancel[id] ?? .distantPast) > 4 {
                unlock(id, name: name.isEmpty ? tr("The phone") : name)
            }
        } else if t == "unlock_result", let w = waiting[id], m.str("id") == w.id {
            if m.bool("ok") == true { end(id, tr("{0} unlocked", w.name)); return }
            switch m.str("reason") {
            case "not_allowed": end(id, tr("Turn on unlocking in AirBridge on {0} first", w.name))
            case "needs_enroll", "needs_enroll_app": end(id, tr("Set up {0}'s lock in AirBridge there, under Settings › Unlock with a computer", w.name))
            case "rejected": end(id, tr("{0} didn't accept the lock. If you changed it, set it up again in AirBridge there.", w.name))
            case "bad_proof": end(id, tr("{0} didn't accept this iPhone's {1} key. If you changed {2}, re-enrol your lock or re-pair {3}.", w.name, Self.label, Self.label, w.name))
            case "service_off": end(id, tr("AirBridge's accessibility service is off on {0}", w.name))
            case "already_open": end(id, tr("{0} is already open", w.name))
            default: end(id, tr("{0} didn't open. Try again.", w.name))
            }
        }
    }

    func peersChanged(_ ids: Set<String>) {
        for k in phones.keys where !ids.contains(k) { phones[k] = nil; nonces[k] = nil }
        for k in waiting.keys where !ids.contains(k) { end(k, tr("{0} disconnected", waiting[k]?.name ?? tr("The phone"))) }
    }
}
