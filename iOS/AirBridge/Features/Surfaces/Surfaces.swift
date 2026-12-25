import ActivityKit
import Combine
import ReplayKit
import SwiftUI
import WidgetKit

/// Keeps what lives outside the app current: the widgets, the Lock Screen card and the keyboard's list of clips.
@MainActor enum Surfaces {
    static let liveKey = "LiveStatusOn"
    static var liveOn: Bool { UserDefaults.standard.object(forKey: liveKey) as? Bool ?? true }

    private static var glance = Glance.load()
    private static var work: DispatchWorkItem?
    private static var heartbeat: Timer?

    static func start() {
        QuickAction.handler = { k in
            switch k {
            case .send: ClipboardSync.shared.requestSend(to: nil)
            case .trackpad: AppModel.shared.openRemote = .first
            }
        }
        NotificationCenter.default.addObserver(forName: UIScreen.capturedDidChangeNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { ScreenShare.captureChanged() }
        }
        ScreenShare.captureChanged()
    }

    static func appActive(_ on: Bool) {
        heartbeat?.invalidate(); heartbeat = nil
        Glance.appIsActive = on
        if on { heartbeat = Timer.scheduledTimer(withTimeInterval: 8, repeats: true) { _ in Glance.appIsActive = true } }
        update(now: true)
    }

    static func peersChanged() { update() }

    static func received(_ text: String, from peerId: String) {
        glance.add(text, from: AppModel.shared.devices.first { $0.id == peerId }?.name ?? tr("another device"))
        glance.save()
    }

    /// The last clips on this iPhone, for the Clear button in Settings.
    static var clipCount: Int { glance.clips.count }
    static func clearClips() { glance.clips = []; glance.save() }

    /// Coalesced: a connect changes devices, batteries and peers within a moment.
    static func update(now: Bool = false) {
        work?.cancel()
        let w = DispatchWorkItem { apply() }
        work = w
        DispatchQueue.main.asyncAfter(deadline: .now() + (now ? 0.1 : 1.5), execute: w)
    }

    private static func apply() {
        let m = AppModel.shared
        guard m.setupDone else { return }
        let old = Dictionary(glance.devices.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var next = glance
        // The keyboard may have added clips since.
        next.clips = Glance.load().clips.isEmpty ? glance.clips : Glance.load().clips
        next.name = m.deviceName
        next.devices = m.devices.map { d in
            let b = m.batteries[d.id]
            return Glance.Device(id: d.id, name: d.name, plat: d.plat, connected: d.connected, pct: b?.pct ?? old[d.id]?.pct, charging: b?.charging ?? false)
        }
        var seenAccNames: Set<String> = []
        var mergedAccessories: [Glance.Accessory] = []
        for d in m.devices where d.connected {
            for a in m.accessories[d.id] ?? [] {
                let norm = a.name.lowercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")
                guard seenAccNames.insert(norm).inserted else { continue }
                mergedAccessories.append(Glance.Accessory(
                    id: "\(d.id):\(a.id)",
                    hostPeerId: d.id,
                    name: a.name,
                    kind: a.kind,
                    pct: a.pct,
                    charging: a.charging,
                    connected: true
                ))
            }
        }
        next.accessories = mergedAccessories.sorted {
            let cmp = $0.name.localizedCaseInsensitiveCompare($1.name)
            return cmp != .orderedSame ? cmp == .orderedAscending : $0.id < $1.id
        }
        let me = BatterySharer.read()
        next.pct = me?.pct
        next.charging = me?.charging ?? false
        next.updated = glance.updated
        if next != glance {
            next.updated = Date()
            glance = next
            next.save()
            WidgetCenter.shared.reloadAllTimelines()
        }
        live()
    }

    // MARK: Lock Screen card. iOS ends one after 8 hours; opening AirBridge starts it again.

    static func live() {
        let devices = glance.devices.sorted { ($0.connected ? 0 : 1, $0.name) < ($1.connected ? 0 : 1, $1.name) }
        let state = LiveStatus.ContentState(devices: Array(devices.prefix(3)).map { var d = $0; d.pct = nil; d.charging = false; return d })
        let running = Activity<LiveStatus>.activities
        guard liveOn, !devices.isEmpty, ActivityAuthorizationInfo().areActivitiesEnabled else {
            for a in running { nonisolated(unsafe) let a = a; Task { await a.end(nil, dismissalPolicy: .immediate) } }
            return
        }
        let content = ActivityContent(state: state, staleDate: nil)
        if let a = running.first(where: { $0.activityState == .active }) {
            if a.content.state != state { nonisolated(unsafe) let a = a; Task { await a.update(content) } }
        } else if UIApplication.shared.applicationState == .active {
            _ = try? Activity.request(attributes: LiveStatus(), content: content)
        }
    }
}

/// This iPhone's screen on a computer. A device keeps one session per iPhone, so while the broadcast extension holds it
/// the app leaves that computer alone and takes it back afterwards.
@MainActor enum ScreenShare {
    static func prepare(_ peerId: String) {
        Glance.broadcastTarget = peerId
        BroadcastPicker.press()
    }

    static func captureChanged() {
        let on = UIScreen.main.isCaptured
        PeerManager.shared.hold(on ? Glance.broadcastTarget : nil)
        AppModel.shared.sharingScreenTo = on ? Glance.broadcastTarget : nil
    }
}

/// iOS starts a broadcast only from its own button. This keeps one off screen and presses it.
@MainActor enum BroadcastPicker {
    private static let view: RPSystemBroadcastPickerView = {
        let v = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 44, height: 44))
        v.preferredExtension = "com.shazan.AirBridge.iOS.Broadcast"
        if let id = Bundle.main.bundleIdentifier { v.preferredExtension = id + ".Broadcast" }
        v.showsMicrophoneButton = false
        return v
    }()

    static func press() {
        for case let b as UIButton in view.subviews { b.sendActions(for: .touchUpInside) }
    }
}
