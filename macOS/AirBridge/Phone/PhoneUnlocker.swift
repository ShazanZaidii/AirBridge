import Combine
import Foundation
import IOBluetooth
import LocalAuthentication

/// Unlock with Touch ID (docs/protocol.md §16). After this Mac checks its owner's fingerprint it asks the phone to
/// open; the phone opens only when Android already trusts its lock screen (Extend Unlock with this Mac as a trusted
/// Bluetooth device), so no PIN is stored, sent or typed anywhere. To keep that trust alive, the Mac holds a plain
/// Bluetooth connection to a phone that turned the feature on, while it is connected over AirBridge.
@MainActor final class PhoneUnlocker: ObservableObject {
    static let shared = PhoneUnlocker()
    static let cap = "unlock_source"
    static let targetCap = "unlock_target"

    struct PhoneLock: Equatable {
        var locked = false
        /// Android would put the lock screen away without a PIN right now.
        var trusted = false
        /// The phone's "Unlock with Touch ID" switch.
        var allowed = false
        var btName: String?
    }

    enum Outcome: Equatable { case opened, needsPin, notAllowed, failed(String), cancelled }

    @Published private(set) var phones: [String: PhoneLock] = [:]
    @Published private(set) var busy: Set<String> = []
    private var waiting: [String: (id: String, done: (Outcome) -> Void)] = [:]
    private var keepAlive: Timer?
    private var loggedLinks = false

    /// Touch ID (or an Apple Watch) can confirm the owner on this Mac.
    nonisolated static var available: Bool {
        var err: NSError?
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometricsOrCompanion, error: &err)
    }

    nonisolated static func parse(_ m: [String: Any]) -> PhoneLock {
        PhoneLock(locked: m["locked"] as? Bool ?? false, trusted: m["trusted"] as? Bool ?? false,
                  allowed: m["allowed"] as? Bool ?? false,
                  btName: (m["bt_name"] as? String).flatMap { $0.isEmpty ? nil : String($0.prefix(100)) })
    }

    nonisolated static func outcome(_ m: [String: Any]) -> Outcome {
        if m["ok"] as? Bool == true { return .opened }
        switch m["reason"] as? String {
        case "needs_pin": return .needsPin
        case "not_allowed": return .notAllowed
        case "cancelled": return .cancelled
        case let r: return .failed(r ?? "failed")
        }
    }

    /// What to tell the user after a try, or nil when the phone opened.
    static func text(_ o: Outcome, phone: String) -> String? {
        switch o {
        case .opened: return nil
        case .needsPin: return "\(phone) wants its PIN this time. Unlock it once by hand; Extend Unlock then keeps it ready for Touch ID."
        case .notAllowed: return "Turn on Unlock with Touch ID in AirBridge's settings on \(phone)."
        case .cancelled: return nil
        case .failed: return "\(phone) didn't open. Try again."
        }
    }

    // MARK: messages (from Session, any queue)

    nonisolated func receive(from peerId: String, type: String, _ m: [String: Any]) {
        Task { @MainActor in
            switch type {
            case "unlock_state":
                self.phones[peerId] = Self.parse(m)
                self.updateKeepAlive()
            case "unlock_result":
                guard let w = self.waiting[peerId], (m["id"] as? String) == w.id else { return }
                self.waiting[peerId] = nil
                self.busy.remove(peerId)
                w.done(Self.outcome(m))
            default: break
            }
        }
    }

    /// The ready peers changed: forget phones that left (their link is no longer held).
    nonisolated func peersChanged(_ list: [PeerInfo]) {
        let ids = Set(list.map(\.id))
        Task { @MainActor in
            for gone in self.phones.keys where !ids.contains(gone) {
                self.phones[gone] = nil
                if let w = self.waiting.removeValue(forKey: gone) { self.busy.remove(gone); w.done(.failed("gone")) }
            }
            self.updateKeepAlive()
        }
    }

    func canOffer(_ peerId: String) -> Bool {
        guard Self.available, let p = phones[peerId] else { return false }
        return p.locked
    }

    // MARK: unlocking

    /// Touch ID first; only then the request goes to the phone.
    func unlock(peerId: String, phoneName: String, done: @escaping (Outcome) -> Void) {
        guard !busy.contains(peerId) else { return }
        if let p = phones[peerId], !p.allowed { done(.notAllowed); return }
        busy.insert(peerId)
        let ctx = LAContext()
        ctx.localizedCancelTitle = "Cancel"
        ctx.evaluatePolicy(.deviceOwnerAuthenticationWithBiometricsOrCompanion, localizedReason: "unlock \(phoneName)") { ok, _ in
            Task { @MainActor in
                guard ok else { self.busy.remove(peerId); done(.cancelled); return }
                let id = UUID().uuidString
                self.waiting[peerId] = (id, done)
                guard PeerManager.shared.send(to: peerId, ["t": "unlock_request", "id": id]) else {
                    self.waiting[peerId] = nil; self.busy.remove(peerId); done(.failed("offline")); return
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
                    MainActor.assumeIsolated {
                        guard self.waiting[peerId]?.id == id else { return }
                        self.waiting[peerId] = nil; self.busy.remove(peerId); done(.failed("timeout"))
                    }
                }
            }
        }
    }

    /// Debug (airbridge://debug/unlock_state): what the Mac knows and holds.
    func debugState() -> String {
        let paired = (IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice] ?? []).map { "\($0.name ?? "?") connected=\($0.isConnected())" }
        return "available=\(Self.available)\nphones=\(phones)\nkeepAlive=\(keepAlive != nil)\nbusy=\(busy)\npaired=\(paired)\n"
    }

    // MARK: Bluetooth link for Extend Unlock

    private func updateKeepAlive() {
        let wanted = phones.values.contains { $0.allowed && $0.btName != nil }
        if wanted, keepAlive == nil {
            keepAlive = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { _ in
                MainActor.assumeIsolated { PhoneUnlocker.shared.holdLinks() }
            }
            holdLinks()
        } else if !wanted {
            keepAlive?.invalidate(); keepAlive = nil
        }
    }

    /// Opens a baseband connection to each paired phone that wants it; Android sees the Mac as connected.
    private func holdLinks() {
        let names = Set(phones.values.filter(\.allowed).compactMap(\.btName))
        let paired = IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice] ?? []
        if !loggedLinks { loggedLinks = true; NSLog("AirBridge unlock: holding Bluetooth for %@ (%d paired)", names.joined(separator: ", "), paired.count) }
        guard !names.isEmpty else { return }
        for d in paired where names.contains(d.name ?? "") && !d.isConnected() {
            let r = d.openConnection()
            if r != kIOReturnSuccess { NSLog("AirBridge unlock: Bluetooth link to %@ failed (%d)", d.name ?? "?", r) }
        }
    }
}
