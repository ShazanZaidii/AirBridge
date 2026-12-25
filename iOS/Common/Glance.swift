import Foundation

/// The little that the widgets, the keyboard and the screen broadcast need to know from the app. The app writes it, they
/// read it, through the Keychain group they all share (encrypted, on this iPhone only).
nonisolated struct Glance: Codable, Equatable {
    struct Device: Codable, Equatable, Hashable, Identifiable {
        var id: String
        var name: String
        var plat: String
        var connected: Bool
        var pct: Int?
        var charging = false
    }

    struct Accessory: Codable, Equatable, Hashable, Identifiable {
        var id: String
        var hostPeerId: String
        var name: String
        var kind: String
        var pct: Int
        var charging = false
        var connected = true

        init(id: String, hostPeerId: String, name: String, kind: String, pct: Int, charging: Bool = false, connected: Bool = true) {
            self.id = id
            self.hostPeerId = hostPeerId
            self.name = name
            self.kind = kind
            self.pct = pct
            self.charging = charging
            self.connected = connected
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            hostPeerId = try c.decode(String.self, forKey: .hostPeerId)
            name = try c.decode(String.self, forKey: .name)
            kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "accessory"
            pct = try c.decode(Int.self, forKey: .pct)
            charging = try c.decodeIfPresent(Bool.self, forKey: .charging) ?? false
            connected = try c.decodeIfPresent(Bool.self, forKey: .connected) ?? true
        }
    }

    struct Clip: Codable, Equatable, Hashable { var text: String; var from: String; var at: Date }

    var name = "iPhone"
    var devices: [Device] = []
    var accessories: [Accessory] = []
    var pct: Int?
    var charging = false
    /// The last few texts other devices copied, newest first.
    var clips: [Clip] = []
    var updated = Date.distantPast

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? "iPhone"
        devices = try c.decodeIfPresent([Device].self, forKey: .devices) ?? []
        accessories = try c.decodeIfPresent([Accessory].self, forKey: .accessories) ?? []
        pct = try c.decodeIfPresent(Int.self, forKey: .pct)
        charging = try c.decodeIfPresent(Bool.self, forKey: .charging) ?? false
        clips = try c.decodeIfPresent([Clip].self, forKey: .clips) ?? []
        updated = try c.decodeIfPresent(Date.self, forKey: .updated) ?? .distantPast
    }

    private static let service = "com.shazan.AirBridge.glance"
    static let maxClips = 8
    static let maxClipLength = 4000

    static func load() -> Glance {
        SharedKeychain.data(service: service, account: "glance").flatMap { try? JSONDecoder().decode(Glance.self, from: $0) } ?? Glance()
    }

    func save() { if let d = try? JSONEncoder().encode(self) { SharedKeychain.set(d, service: Self.service, account: "glance") } }

    mutating func add(_ text: String, from: String) {
        let t = String(text.prefix(Self.maxClipLength))
        clips.removeAll { $0.text == t }
        clips.insert(Clip(text: t, from: from, at: Date()), at: 0)
        if clips.count > Self.maxClips { clips.removeLast(clips.count - Self.maxClips) }
    }

    // MARK: Who owns the connection. A device keeps one session per iPhone, so the app and its extensions take turns.

    /// The app is on the screen right now (it refreshes this while it is).
    static var appIsActive: Bool {
        get { Double(SharedKeychain.string(service: service, account: "app-active") ?? "").map { Date().timeIntervalSince1970 - $0 < 20 } ?? false }
        set {
            if newValue { SharedKeychain.set(Data(String(Date().timeIntervalSince1970).utf8), service: service, account: "app-active") }
            else { SharedKeychain.delete(service: service, account: "app-active") }
        }
    }

    /// The device the next screen broadcast goes to.
    static var broadcastTarget: String? {
        get { SharedKeychain.string(service: service, account: "broadcast-target") }
        set {
            if let newValue { SharedKeychain.set(Data(newValue.utf8), service: service, account: "broadcast-target") }
            else { SharedKeychain.delete(service: service, account: "broadcast-target") }
        }
    }
}

/// Lightweight cross-device Screen Time summary shared between the iOS app and the ScreenTimeWidget
/// via the same shared Keychain group as `Glance`.
nonisolated struct ScreenTimeGlance: Codable, Equatable {
    struct DayPoint: Codable, Equatable, Hashable {
        var day: String
        var seconds: Int
    }

    struct TopApp: Codable, Equatable, Hashable, Identifiable {
        var id: String
        var name: String
        var seconds: Int
        var platform: String
    }

    var dayKey: String = ""
    var todaySeconds: Int = 0
    /// Mean of previous days with data (up to 7), nil when none yet.
    var averageSeconds: Int?
    /// Up to 14 recent days, oldest first, ending on `dayKey`.
    var trend: [DayPoint] = []
    /// Today's 24 hourly buckets (seconds per hour), aggregated across devices.
    var hours: [Int] = []
    /// Top apps today (up to 6), most used first.
    var topApps: [TopApp] = []
    /// Number of paired devices that have reported screen time.
    var deviceCount: Int = 0
    var updated: Date = .distantPast

    static let widgetKind = "AirBridgeScreenTime"
    private static let service = "com.shazan.AirBridge.glance"
    private static let account = "screen-time"

    var isEmpty: Bool { deviceCount == 0 && todaySeconds == 0 && topApps.isEmpty }

    static func load() -> ScreenTimeGlance {
        SharedKeychain.data(service: service, account: account)
            .flatMap { try? JSONDecoder().decode(ScreenTimeGlance.self, from: $0) } ?? ScreenTimeGlance()
    }

    func save() {
        if let d = try? JSONEncoder().encode(self) {
            SharedKeychain.set(d, service: Self.service, account: Self.account)
        }
    }

    static func dayKey(for date: Date = Date(), calendar: Calendar = .current) -> String {
        let c = calendar.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    static func date(fromKey key: String, calendar: Calendar = .current) -> Date? {
        let parts = key.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return calendar.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    }

    static func formatDuration(_ seconds: Int) -> String {
        let s = max(0, seconds)
        if s >= 3600 {
            let h = s / 3600, m = (s % 3600) / 60
            return m == 0 ? tr("{0}h", h) : tr("{0}h {1}m", h, m)
        }
        if s >= 60 { return tr("{0}m", s / 60) }
        return s == 0 ? tr("{0}m", 0) : tr("{0}s", s)
    }

    /// "+1h 12m" / "−25m" against the average, or nil when under 5 minutes.
    static func formatDelta(today: Int, average: Int?) -> (text: String, up: Bool)? {
        guard let average else { return nil }
        let d = today - average
        guard abs(d) >= 300 else { return nil }
        return ((d > 0 ? "+" : "−") + formatDuration(abs(d)), d > 0)
    }
}
