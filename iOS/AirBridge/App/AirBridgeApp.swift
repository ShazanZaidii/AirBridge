import SwiftUI
import UserNotifications

@main
struct AirBridgeApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @Environment(\.scenePhase) private var phase
    @State private var model = AppModel.shared

    var body: some Scene {
        WindowGroup {
            LanguageRoot { RootView() }
                .environment(model)
                .preferredColorScheme(.dark)
                .onOpenURL { url in
                    guard url.scheme == "airbridge" else { return }
                    let q = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
                    switch url.host {
                    case "pair": PeerManager.shared.pair(link: url)
                    case "send": ClipboardSync.shared.requestSend(to: q.first { $0.name == "to" }?.value)
                    case "remote": if let id = q.first(where: { $0.name == "id" })?.value { model.openRemote = .device(id) }
                    case "screentime": model.openScreenTime = true
                    default: break
                    }
                }
        }
        .onChange(of: phase) { _, now in
            switch now {
            case .active:
                Background.returned()
                PeerManager.shared.appBecameActive()
                ClipboardSync.shared.appBecameActive()
                model.loadReceived()
                AirWebSession.shared.returned()
                Surfaces.appActive(true)
            case .background:
                Surfaces.appActive(false)
                Background.left()
            default:
                break
            }
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        // Builds before the share sheet kept these in the app's private Keychain group; the share sheet needs them too.
        SharedKeychain.moveToSharedGroup(service: "com.shazan.AirBridge.identity")
        SharedKeychain.moveToSharedGroup(service: "com.shazan.AirBridge.peers")
        ClipboardInbox.purgeOld()
        Outbox.purge()
        #if DEBUG
        if FakeBroadcast.runIfAsked() { return true }
        #endif
        Surfaces.start()
        if AppModel.shared.setupDone { Start.network(); WakeLink.shared.refresh() }
        return true
    }

    /// Banners show while AirBridge is open too.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async
        -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }
}

/// Starts the network half once (after the setup guide, or at launch when setup is done).
@MainActor enum Start {
    private static var started = false
    static func network() {
        guard !started else { return }
        started = true
        RemoteHub.start()
        PeerManager.shared.start()
        ClipboardSync.shared.start()
        BatterySharer.shared.start()
    }
}

/// iOS suspends an app soon after it leaves the screen. AirBridge uses the half minute it may ask for: a transfer in
/// flight goes on, a quick look at another app doesn't break the connection, and then it says goodbye properly. A wake
/// over Bluetooth (§17) gets the same treatment: connect, collect, goodbye.
@MainActor enum Background {
    private static var task: UIBackgroundTaskIdentifier = .invalid
    private static var until = Date()
    private static var timer: Timer?

    static func left() { hold(for: 8) }

    /// A computer has something for this iPhone.
    static func wake() {
        Start.network()
        PeerManager.shared.appBecameActive()
        if UIApplication.shared.applicationState != .active { hold(for: 9) }
    }

    /// Back on the screen: no goodbye after all.
    static func returned() { timer?.invalidate(); timer = nil; end() }

    private static func hold(for seconds: TimeInterval) {
        until = max(until, Date().addingTimeInterval(seconds))
        if task == .invalid { task = UIApplication.shared.beginBackgroundTask(withName: "airbridge") { finish() } }
        guard timer == nil else { return }
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in
            MainActor.assumeIsolated {
                let busy = AirWebSession.shared.isBusy || AppModel.shared.transfers.contains { if case .active = $0.phase { return true }; if case .waiting = $0.phase { return true }; return false }
                // 3 s in hand: the goodbye has to leave before iOS stops the app.
                if (Date() > until && !busy) || (UIApplication.shared.backgroundTimeRemaining < 3 && !LongSend.isRunning) { finish() }
            }
        }
    }

    private static func finish() {
        timer?.invalidate(); timer = nil
        guard UIApplication.shared.applicationState != .active else { end(); return }
        PeerManager.shared.sleep()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { end() }
    }

    private static func end() {
        guard task != .invalid else { return }
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
    }
}
