import UIKit
import Observation
import WidgetKit

/// Time in one app on one day, as another device reported it (§15).
nonisolated struct TimeApp: Codable, Hashable, Identifiable { var id: String; var name: String; var seconds: Int }
nonisolated struct TimeDay: Codable, Hashable { var day: String; var seconds: Int; var hours: [Int]; var apps: [TimeApp]; var unlocks: Int?; var notifs: Int? }
nonisolated struct TimeDevice: Codable, Hashable, Identifiable { var id: String; var name: String; var plat: String; var updated: Date; var days: [TimeDay] }

/// Your other devices' screen time. Kept on this iPhone only (30 days), and forgotten with the device. iOS never lets an
/// app read or pass on the iPhone's own Screen Time, so it isn't part of this.
@MainActor @Observable final class ScreenTimeStore {
    static let shared = ScreenTimeStore()

    private(set) var devices: [TimeDevice] = []
    private(set) var icons: [String: UIImage] = [:]

    private static var file: URL { URL.applicationSupportDirectory.appending(path: "screen-time.json") }
    private static var iconDir: URL { URL.applicationSupportDirectory.appending(path: "screen-time-icons", directoryHint: .isDirectory) }

    private init() {
        devices = (try? JSONDecoder().decode([TimeDevice].self, from: Data(contentsOf: Self.file))) ?? []
        for u in (try? FileManager.default.contentsOfDirectory(at: Self.iconDir, includingPropertiesForKeys: nil)) ?? [] {
            if let id = u.deletingPathExtension().lastPathComponent.removingPercentEncoding, let img = UIImage(contentsOfFile: u.path) { icons[id] = img }
        }
        syncWidget()
    }

    static func dayKey(_ d: Date = Date()) -> String {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: d)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    /// The page is open: ask everyone who can answer for fresh numbers.
    func request() {
        for p in PeerManager.shared.peers() where p.caps.contains("screentime_source") {
            PeerManager.shared.send(to: p.id, ["t": "screen_time_request"])
        }
    }

    func receive(_ peer: PeerInfo, _ t: String, _ m: [String: Any]) {
        if t == "screen_time_icon" {
            guard let id = m.str("id"), id.count <= 200, icons[id] == nil, let d = m.str("png").flatMap({ Data(base64Encoded: $0) }), d.count <= 96 * 1024,
                  let img = UIImage(data: d) else { return }
            icons[id] = img
            try? FileManager.default.createDirectory(at: Self.iconDir, withIntermediateDirectories: true)
            if let name = id.addingPercentEncoding(withAllowedCharacters: .urlUnreservedStrict) { try? d.write(to: Self.iconDir.appending(path: name + ".png")) }
            return
        }
        guard let raw = m["days"] as? [[String: Any]] else { return }
        let days = raw.suffix(31).compactMap(Self.parse)
        guard !days.isEmpty else { return }
        var all = Dictionary((devices.first { $0.id == peer.id }?.days ?? []).map { ($0.day, $0) }, uniquingKeysWith: { a, _ in a })
        for d in days { all[d.day] = d }
        let kept = Array(all.values.sorted { $0.day < $1.day }.suffix(30))
        devices.removeAll { $0.id == peer.id }
        devices.append(TimeDevice(id: peer.id, name: peer.name, plat: peer.platform, updated: Date(), days: kept))
        devices.sort { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        save()
    }

    func forget(_ id: String) { devices.removeAll { $0.id == id }; save() }

    private func save() {
        try? FileManager.default.createDirectory(at: URL.applicationSupportDirectory, withIntermediateDirectories: true)
        try? JSONEncoder().encode(devices).write(to: Self.file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        syncWidget()
    }

    private func syncWidget() {
        let now = Date()
        let cal = Calendar.current
        let todayKey = Self.dayKey(now)
        let startOfToday = cal.startOfDay(for: now)

        var perDay: [String: Int] = [:]
        for d in devices {
            for day in d.days { perDay[day.day, default: 0] += max(0, day.seconds) }
        }
        let todaySeconds = perDay[todayKey] ?? 0

        let previous = perDay.filter { $0.key < todayKey && $0.value > 0 }.sorted { $0.key > $1.key }.prefix(7)
        let averageSeconds = previous.isEmpty ? nil : previous.map(\.value).reduce(0, +) / previous.count

        let firstKey = perDay.filter { $0.value > 0 }.keys.min() ?? todayKey
        let firstDate = ScreenTimeGlance.date(fromKey: firstKey, calendar: cal) ?? startOfToday
        let span = (cal.dateComponents([.day], from: cal.startOfDay(for: firstDate), to: startOfToday).day ?? 0) + 1
        let count = min(14, max(1, span))
        var trend: [ScreenTimeGlance.DayPoint] = []
        if !devices.isEmpty {
            for back in stride(from: count - 1, through: 0, by: -1) {
                guard let d = cal.date(byAdding: .day, value: -back, to: startOfToday) else { continue }
                let key = Self.dayKey(d)
                trend.append(.init(day: key, seconds: perDay[key] ?? 0))
            }
        }

        let todayHours = hours(nil, day: todayKey)

        var byApp: [String: (name: String, seconds: Int, bestPlat: String, bestSeconds: Int)] = [:]
        for d in devices {
            guard let day = d.days.first(where: { $0.day == todayKey }) else { continue }
            for a in day.apps where a.seconds > 0 {
                var e = byApp[a.id] ?? (name: a.name, seconds: 0, bestPlat: d.plat, bestSeconds: 0)
                e.seconds += a.seconds
                if a.seconds > e.bestSeconds { e.bestPlat = d.plat; e.bestSeconds = a.seconds }
                if e.name.isEmpty { e.name = a.name }
                byApp[a.id] = e
            }
        }
        let topApps = byApp.map {
            ScreenTimeGlance.TopApp(id: $0.key, name: $0.value.name.isEmpty ? $0.key : $0.value.name,
                                    seconds: $0.value.seconds, platform: $0.value.bestPlat)
        }
        .sorted { $0.seconds != $1.seconds ? $0.seconds > $1.seconds : $0.name < $1.name }

        let old = ScreenTimeGlance.load()
        var next = ScreenTimeGlance(
            dayKey: todayKey,
            todaySeconds: todaySeconds,
            averageSeconds: averageSeconds,
            trend: trend,
            hours: todayHours.contains(where: { $0 > 0 }) ? todayHours : [],
            topApps: Array(topApps.prefix(6)),
            deviceCount: devices.count,
            updated: old.updated
        )
        if next != old {
            next.updated = now
            next.save()
            WidgetCenter.shared.reloadTimelines(ofKind: ScreenTimeGlance.widgetKind)
        }
    }

    private nonisolated static func parse(_ d: [String: Any]) -> TimeDay? {
        guard let day = d.str("day"), day.count == 10, let s = d.int("s") else { return nil }
        let hours = (d["hours"] as? [Any])?.compactMap { ($0 as? NSNumber)?.intValue } ?? []
        let apps = (d["apps"] as? [[String: Any]] ?? []).prefix(50).compactMap { a -> TimeApp? in
            guard let id = a.str("id"), !id.isEmpty, id.count <= 200, let s = a.int("s"), s > 0 else { return nil }
            return TimeApp(id: id, name: String((a.str("name") ?? id).prefix(80)), seconds: min(86_400, s))
        }
        return TimeDay(day: day, seconds: min(86_400, max(0, s)), hours: hours.count == 24 ? hours.map { min(3600, max(0, $0)) } : [],
                       apps: apps, unlocks: d.int("unlocks"), notifs: d.int("notifs"))
    }

    // MARK: What the page shows. `device` nil = all of them.

    func days(_ device: String?) -> [TimeDevice] { device.map { id in devices.filter { $0.id == id } } ?? devices }

    func total(_ device: String?, day: String) -> Int { days(device).reduce(0) { $0 + ($1.days.first { $0.day == day }?.seconds ?? 0) } }

    func hours(_ device: String?, day: String) -> [Int] {
        var out = [Int](repeating: 0, count: 24)
        for d in days(device) { for (i, v) in (d.days.first { $0.day == day }?.hours ?? []).enumerated() where i < 24 { out[i] += v } }
        return out
    }

    func apps(_ device: String?, day: String) -> [TimeApp] {
        var by: [String: TimeApp] = [:]
        for d in days(device) { for a in d.days.first(where: { $0.day == day })?.apps ?? [] { by[a.id, default: TimeApp(id: a.id, name: a.name, seconds: 0)].seconds += a.seconds } }
        return by.values.sorted { $0.seconds != $1.seconds ? $0.seconds > $1.seconds : $0.name < $1.name }
    }

    nonisolated static func text(_ s: Int) -> String {
        let h = s / 3600, m = (s % 3600) / 60
        return h == 0 ? tr("{0}m", m) : (m == 0 ? tr("{0}h", h) : tr("{0}h {1}m", h, m))
    }
}
