import Foundation
import IOKit.ps

/// Tells computers that list batteries (`battery_sink`: Windows' device list, Linux's Batteries widget) how full this
/// MacBook's battery is (`dev_battery`, docs/protocol.md §14), as a Windows laptop and Linux do. Nothing is sent from a
/// Mac without a battery. Checked every 30 s and sent only when the percentage or charging changed, plus once to each
/// device that connects.
nonisolated final class MacBatterySharer: @unchecked Sendable {
    static let shared = MacBatterySharer()

    private let queue = DispatchQueue(label: "com.shazan.airbridge.battery-share")
    private var sentTo: Set<String> = []
    private var last: Level?
    private var timer: DispatchSourceTimer?

    struct Level: Equatable { let pct: Int; let charging: Bool }

    /// The internal battery: percent and charging (charging, or full on power).
    static func read() -> Level? {
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] else { return nil }
        for ps in list {
            guard let d = IOPSGetPowerSourceDescription(info, ps)?.takeUnretainedValue() as? [String: Any],
                  d[kIOPSTypeKey] as? String == kIOPSInternalBatteryType,
                  let cur = d[kIOPSCurrentCapacityKey] as? Int, let max = d[kIOPSMaxCapacityKey] as? Int, max > 0 else { continue }
            let pct = Swift.min(100, Swift.max(0, cur * 100 / max))
            let onAC = d[kIOPSPowerSourceStateKey] as? String == kIOPSACPowerValue
            let charging = (d[kIOPSIsChargingKey] as? Bool ?? false) || (onAC && (d[kIOPSIsChargedKey] as? Bool ?? false))
            return Level(pct: pct, charging: charging)
        }
        return nil
    }

    static func message(_ l: Level) -> [String: Any] { ["t": "dev_battery", "pct": l.pct, "charging": l.charging] }

    /// The set of ready peers changed: new ones that list batteries get the level now.
    func peersChanged(_ peers: [PeerInfo]) {
        queue.async { [self] in
            let sinks = peers.filter { $0.caps.contains("battery_sink") }
            sentTo = sentTo.intersection(sinks.map(\.id))
            startTimerIfNeeded(hasSinks: !sinks.isEmpty)
            guard let level = Self.read() else { return }
            last = level
            for p in sinks where !sentTo.contains(p.id) {
                if PeerManager.shared.send(to: p.id, Self.message(level)) { sentTo.insert(p.id) }
            }
        }
    }

    private func startTimerIfNeeded(hasSinks: Bool) {
        if !hasSinks { timer?.cancel(); timer = nil; return }
        guard timer == nil else { return }
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 30, repeating: 30, leeway: .seconds(5))
        t.setEventHandler { [weak self] in self?.tick() }
        t.resume()
        timer = t
    }

    private func tick() {
        guard let level = Self.read(), level != last else { return }
        last = level
        for p in PeerManager.shared.peers() where p.caps.contains("battery_sink") {
            _ = PeerManager.shared.send(to: p.id, Self.message(level))
        }
    }
}
