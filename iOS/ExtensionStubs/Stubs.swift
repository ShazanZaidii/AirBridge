import Foundation
import Observation

// The shared network code reports to these names. The keyboard and the screen broadcast only need who is connected and
// the clipboard; everything else is a no-op here (the app has the real ones).

@MainActor @Observable final class AppModel {
    static let shared = AppModel()
    var devices: [DeviceRow] = []
    var readyPeers: [PeerInfo] = []
    var staleOffer: StaleOffer?
    var message: String?

    func applyNetwork(devices: [DeviceRow], hosts: [HostRow]) { self.devices = devices }
    func notice(_ text: String) { message = text }
    /// Pairing happens in the app, never here.
    func showPairPrompt(_ p: PairPrompt) { PeerManager.shared.respondToPairing(promptId: p.id, accept: false) }
    func endPairPrompt(_ id: String) {}
}

@MainActor enum TransferUI {
    static func update(_ s: TransferStatus) {}
    static func receivedFiles(_ urls: [URL], from peer: String) {}
    static func receivedClipboard(_ urls: [URL], from peer: String) { for u in urls { try? FileManager.default.removeItem(at: u) } }
}

nonisolated enum ClipboardSync {
    nonisolated(unsafe) static var onText: ((String, String) -> Void)?
    static func receive(_ msg: [String: Any], from peerId: String) {
        guard !PeerStore.shared.isClipboardOff(peerId) else { return }
        guard msg.str("kind") == "text", let t = msg.str("text"), !t.isEmpty, t.utf8.count <= Proto.clipMaxBytes else { return }
        onText?(t, peerId)
    }
}

nonisolated enum DeviceBatteries { static func receive(from peerId: String, _ msg: [String: Any]) {} }

nonisolated enum NotifCenter {
    static func receive(from peer: PeerInfo, _ msg: [String: Any]) {}
    static func peersChanged(_ peers: [PeerInfo]) {}
}

nonisolated final class BatterySharer: Sendable {
    static let shared = BatterySharer()
    func peersChanged(_ peers: [PeerInfo]) {}
}

nonisolated enum ClipboardInbox {
    static var directory: URL { FileManager.default.temporaryDirectory.appendingPathComponent("clip-in", isDirectory: true) }
}
