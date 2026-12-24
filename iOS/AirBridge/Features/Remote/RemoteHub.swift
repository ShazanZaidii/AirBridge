import Foundation
import Observation

/// Where the network's screen, remote-control, screen-time and unlock messages go. `start()` runs before the first
/// connection.
@MainActor @Observable final class RemoteHub {
    static let shared = RemoteHub()

    /// The screen on show, if any.
    private(set) var screen: ScreenSession?
    /// Who holds the other device right now (§8.6 `ctl_busy`), shown for a moment.
    private(set) var busy: String?
    private var busyWork: DispatchWorkItem?
    /// The same session for the video thread.
    nonisolated private let live = LiveScreen()

    nonisolated static func start() {
        Proto.caps = Proto.appCaps + (FaceUnlock.available ? ["unlock_source"] : [])
        SessionHooks.message = { peer, t, m in
            let box = UncheckedBox(m)
            onMain { RemoteHub.shared.receive(peer, t, box.value) }
        }
        SessionHooks.video = { id, d in RemoteHub.shared.live.frame(id, d) }
        SessionHooks.peers = { list in onMain { RemoteHub.shared.peersChanged(list) } }
    }

    func open(_ s: ScreenSession) { screen?.stop(); screen = s; live.set(s); s.start() }
    func close() { screen?.stop(); screen = nil; live.set(nil) }

    private func receive(_ peer: PeerInfo, _ t: String, _ m: [String: Any]) {
        switch t {
        case _ where t.hasPrefix("mirror_"), "error":
            if screen?.peerId == peer.id { screen?.receive(t, m) }
        case "ctl_busy":
            busy = m.str("holder") ?? tr("another device")
            busyWork?.cancel()
            let w = DispatchWorkItem { [weak self] in self?.busy = nil }
            busyWork = w
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.5, execute: w)
        case "screen_time", "screen_time_icon":
            ScreenTimeStore.shared.receive(peer, t, m)
        case _ where t.hasPrefix("unlock_"):
            FaceUnlock.shared.receive(peer.id, t, m, name: peer.name)
        default: break
        }
    }

    private func peersChanged(_ list: [PeerInfo]) {
        let ids = Set(list.map(\.id))
        if let s = screen, !ids.contains(s.peerId) { s.gone() }
        FaceUnlock.shared.peersChanged(ids)
        Surfaces.peersChanged()
    }
}

/// A non-Sendable value that is handed over once, never shared.
nonisolated struct UncheckedBox<T>: @unchecked Sendable { let value: T; init(_ v: T) { value = v } }

/// The session that gets video frames, readable from the network thread.
nonisolated final class LiveScreen: @unchecked Sendable {
    private let lock = NSLock()
    private var peer: String?
    private weak var session: ScreenSession?
    @MainActor func set(_ s: ScreenSession?) { lock.lock(); session = s; peer = s?.peerId; lock.unlock() }
    func frame(_ id: String, _ d: Data) {
        lock.lock(); let s = peer == id ? session : nil; lock.unlock()
        s?.frame(d)
    }
}

extension PeerInfo {
    nonisolated var isComputer: Bool { ["macos", "windows", "linux"].contains(platform) }
    /// Takes a pointer and keys from this iPhone.
    nonisolated var takesInput: Bool { caps.contains("ctl_target") }
    nonisolated var showsScreen: Bool { caps.contains("mirror_source") }
}
