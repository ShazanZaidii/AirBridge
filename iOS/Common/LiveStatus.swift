import ActivityKit
import AppIntents
import Foundation

/// The card on the Lock Screen and in the Dynamic Island: your devices, one tap from sending the clipboard to them.
nonisolated struct LiveStatus: ActivityAttributes {
    struct ContentState: Codable, Hashable { var devices: [Glance.Device] }
}

/// Links the widgets, the card and the controls use to open AirBridge at the right place.
nonisolated enum AppLink {
    static func send(to id: String? = nil) -> URL { URL(string: "airbridge://send" + (id.map { "?to=\($0)" } ?? ""))! }
    static func remote(_ id: String) -> URL { URL(string: "airbridge://remote?id=\(id)")! }
    static let home = URL(string: "airbridge://home")!
    static let screenTime = URL(string: "airbridge://screentime")!
}

/// Control Center, the Lock Screen's corner buttons and the Action Button. iOS lets only an app on the screen read the
/// clipboard, so these open AirBridge, which sends and says so.
struct OpenAndSendIntent: AppIntent {
    static let title: LocalizedStringResource = "Send Clipboard with AirBridge"
    static let description = IntentDescription("Opens AirBridge and sends what you copied to your devices.")
    static let openAppWhenRun = true
    static let isDiscoverable = false
    @MainActor func perform() async throws -> some IntentResult { QuickAction.run(.send); return .result() }
}

struct OpenTrackpadIntent: AppIntent {
    static let title: LocalizedStringResource = "AirBridge Trackpad"
    static let description = IntentDescription("Opens AirBridge as a trackpad for your computer.")
    static let openAppWhenRun = true
    @MainActor func perform() async throws -> some IntentResult { QuickAction.run(.trackpad); return .result() }
}

/// Hands an intent to the app; kept until the app is ready when the intent is what launched it.
@MainActor enum QuickAction {
    enum Kind { case send, trackpad }
    private static var pending: Kind?
    static var handler: ((Kind) -> Void)? { didSet { if let p = pending, let h = handler { pending = nil; h(p) } } }
    static func run(_ k: Kind) { if let h = handler { h(k) } else { pending = k } }
}
