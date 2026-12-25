import CoreImage
import SwiftUI
import Intents
import UserNotifications
import AppKit

enum FilterType: String, Codable, CaseIterable {
    case startsWith = "Starts With"
    case endsWith = "Ends With"
    case contains = "Contains"
}

struct ClipboardFilter: Codable, Identifiable, Hashable {
    var id = UUID()
    var type: FilterType
    var keyword: String
}

class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    static var shared: AppDelegate?
    private var targetWindowController: NSWindowController?

    func applicationWillFinishLaunching(_ notification: Notification) {
        AppDelegate.shared = self
        // Registered before launch completes so the URL that launched us is not missed.
        NSAppleEventManager.shared().setEventHandler(
            self, andSelector: #selector(handleURLEvent(_:withReplyEvent:)),
            forEventClass: AEEventClass(kInternetEventClass), andEventID: AEEventID(kAEGetURL))
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        AppWindows.shared.start()
        HotkeyPanel.shared.start() // a keyboard shortcut opens the panel even when the menu bar icon is hidden
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let show = UNNotificationAction(identifier: "SHOW_IN_FINDER", title: tr("Show in Finder"), options: [])
        let open = UNNotificationAction(identifier: "OPEN_FILE", title: tr("Open"), options: [])
        center.setNotificationCategories(Set([
            UNNotificationCategory(identifier: "FILE_TRANSFER", actions: [show, open], intentIdentifiers: [], options: []),
        ] + PhoneNotifCenter.categories))
        center.requestAuthorization(options: [.alert, .sound]) { _, _ in }
        MacFocus.prepare() // calls show but don't ring during a Focus or DND (#11)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { SetupGuideWindow.shared.showIfFirstRun() } // #15

        AppModel.shared.startObservingControlStatus()
        TipsWindow.shared.decide(usedBefore: !PeerStore.shared.all().isEmpty)
        Words.tellWidget()
        Updater.shared.start()
        PeerManager.shared.start()
        WakeLink.shared.refresh() // only while an iPhone is paired (§17)
        ClipboardSync.shared.start()
        MacScreenshots.shared.start()
        ShareInbox.purgeStale()
        DropItems.purgeStale()
        // The device pictures in the Batteries widget come from types AirBridge declares: make sure the system knows them.
        LSRegisterURL(Bundle.main.bundleURL as CFURL, false)
        // Finder's right-click menu: "Send with AirBridge" (Services). The file goes through the same dock as a drop.
        NSApp.servicesProvider = self
        NSUpdateDynamicServices()
        InputInterceptor.shared.start()
        DropDock.shared.start()
        PhoneNotifCenter.shared.start()
        LocalScreenTime.shared.start() // this Mac's screen time for the AirBridge widget
        ScreenTimeHub.shared.reloadAfterUpdate()
        NotificationCenterWatch.shared.start() // the widget refreshes when Notification Center opens
        DesktopWidgetWatch.shared.start() // and when widgets on the desktop come into view
        LoginItem.applyDefault()
    }

    func applicationWillTerminate(_ notification: Notification) {
        AirWebWindow.shared.shutdown()
        DevicePowerSources.shared.removeAll()
        PeerManager.shared.shutdown()
    }

    /// The "Send with AirBridge" service: the chosen files, handled like a drop on the menu bar icon.
    @objc func sendWithAirBridge(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        guard !DropItems.fileURLs(pboard).isEmpty else {
            error.pointee = tr("Choose files to send") as NSString
            return
        }
        _ = DropDock.shared.dropOnIcon(pboard)
    }

    @objc func handleURLEvent(_ event: NSAppleEventDescriptor, withReplyEvent replyEvent: NSAppleEventDescriptor) {
        guard let s = event.paramDescriptor(forKeyword: AEKeyword(keyDirectObject))?.stringValue,
              let url = URL(string: s), url.scheme == "airbridge" else { return }
        switch url.host {
        case "share":
            let batch = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first { $0.name == "batch" }?.value
            ShareInbox.open(batch: batch)
        case "pair":
            PeerManager.shared.pair(link: url)
        case "screentime":
            // A click on the AirBridge Screen Time widget.
            ScreenTimeWindow.shared.show(device: STLink.device(in: url))
            if STLink.wantsFullDiskAccess(in: url),
               let prefs = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles") {
                NSWorkspace.shared.open(prefs)
            }
        #if DEBUG
        case "debug":
            // airbridge://debug/action?name=mission_control&via=coredock - test one action path locally.
            let q = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            if url.path == "/action", let name = q.first(where: { $0.name == "name" })?.value {
                Injector.shared.debugAction(name, via: q.first(where: { $0.name == "via" })?.value)
            }
            // airbridge://debug/accept_pairing - answer every open pairing prompt with Accept (test rigs).
            if url.path == "/accept_pairing" {
                for p in AppModel.shared.pairPrompts { AppModel.shared.respond(to: p, accept: true) }
            }
            // airbridge://debug/share_send?to=id1,id2 - the share window's Send with exactly those devices
            // picked (always name them: a real phone may be connected too).
            if url.path == "/share_send", let to = q.first(where: { $0.name == "to" })?.value {
                let wanted = Set(to.split(separator: ",").map(String.init))
                let ids = AppModel.shared.readyPeers.filter { $0.caps.contains("xfer") && wanted.contains($0.id) }.map(\.id)
                InputLog.shared.log("debug share_send: \(AppModel.shared.pendingShare.count) file(s) to \(ids.count) device(s)")
                AppModel.shared.sendPendingShare(to: ids)
                closeTargetSelection()
            }
            // airbridge://debug/mirror?to=ID - open the phone mirror window for that phone (test rigs).
            // airbridge://debug/mirror_tap?to=ID&x=0.5&y=0.5[&b=1] - a click (b=1 right) at that spot of the mirrored screen.
            // airbridge://debug/drop_send?to=ID&file=/path - what a drop on the dock does with one device
            //   (undo card, then the transfer card).
            let to = q.first(where: { $0.name == "to" })?.value
            let peer = AppModel.shared.readyPeers.first { $0.id == to }
            if url.path == "/mirror", let peer { PhoneMirrorWindows.shared.show(peer) }
            // airbridge://debug/focus?out=/path.txt - the Focus status API: authorization and whether a Focus is on.
            if url.path == "/focus", let out = q.first(where: { $0.name == "out" })?.value {
                let line = "auth=\(INFocusStatusCenter.default.authorizationStatus.rawValue) focusOn=\(MacFocus.isOn)"
                try? line.write(toFile: out, atomically: true, encoding: .utf8)
            }
            // airbridge://debug/setup?page=N&out=/path.png - the setup guide at page N, drawn into a PNG (design review).
            if url.path == "/setup" {
                let page = Int(q.first(where: { $0.name == "page" })?.value ?? "") ?? 0
                if let out = q.first(where: { $0.name == "out" })?.value {
                    let m = SetupModel(); m.page = page
                    let r = ImageRenderer(content: SetupGuideView(model: m, close: {}).environment(\.colorScheme, .dark))
                    r.scale = 1
                    if let cg = r.cgImage { try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: out)) }
                } else { SetupGuideWindow.shared.show() }
            }
            #if DEBUG
            // airbridge://debug/lag?to=ID&secs=5&hand=1&out=/path.txt - how long a small message takes there and back.
            if url.path == "/lag", let to = q.first(where: { $0.name == "to" })?.value, let out = q.first(where: { $0.name == "out" })?.value {
                LagProbe.shared.run(to: to, secs: Double(q.first(where: { $0.name == "secs" })?.value ?? "") ?? 5, hand: q.first(where: { $0.name == "hand" })?.value == "1", out: out)
            }
            #endif
            // airbridge://debug/tips?topic=N&out=/path.png - the tips window at topic N, drawn into a PNG (design review).
            if url.path == "/tips", let out = q.first(where: { $0.name == "out" })?.value {
                let r = ImageRenderer(content: TipsView(topic: Int(q.first(where: { $0.name == "topic" })?.value ?? "") ?? 0, scrolls: false).frame(width: 820, height: 620).environment(\.colorScheme, .dark))
                r.scale = 1
                if let cg = r.cgImage { try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: out)) }
            }
            // airbridge://debug/displays?out=/path.png - the Displays window, drawn into a PNG (design review).
            // Optional mock=2 renders a realistic dual-monitor desktop geometry for design previews.
            if url.path == "/displays", let out = q.first(where: { $0.name == "out" })?.value {
                let mockCount = Int(q.first(where: { $0.name == "mock" })?.value ?? "") ?? 0
                let previewGeo: DisplayGeometry? = if mockCount >= 2 {
                    {
                        let main = CGRect(x: 0, y: 0, width: 1512, height: 982)
                        let ext = CGRect(x: 1512, y: -260, width: 2560, height: 1440)
                        return DisplayGeometry(rects: [main, ext], mainRect: main, union: main.union(ext))
                    }()
                } else { nil }
                let host = NSHostingView(rootView: DisplayArrangementView(previewGeo: previewGeo).fixedSize().environment(\.colorScheme, .dark))
                host.appearance = NSAppearance(named: .darkAqua)
                let size = host.fittingSize
                host.frame = NSRect(origin: .zero, size: size)
                host.layoutSubtreeIfNeeded()
                if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
                    host.cacheDisplay(in: host.bounds, to: rep)
                    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: out))
                }
            }
            // airbridge://debug/notif_click?title=Connected - a click on that notification in the panel (opens it in the mirror).
            if url.path == "/notif_click", let t = q.first(where: { $0.name == "title" })?.value,
               let n = PhoneNotifCenter.shared.store.items.values.first(where: { $0.title == t }) {
                PhoneNotifCenter.shared.openInMirror(n)
            }
            // airbridge://debug/mirror_frame?to=ID&out=/path.txt - that mirror window's frame.
            if url.path == "/mirror_frame", let to, let out = q.first(where: { $0.name == "out" })?.value {
                try? (PhoneMirrorWindows.shared.debugFrame(to).map { NSStringFromRect($0) } ?? "none").write(toFile: out, atomically: true, encoding: .utf8)
            }
            // airbridge://debug/mirror_max?to=ID - the maximise button of that phone's mirror window.
            if url.path == "/mirror_max", let to { PhoneMirrorWindows.shared.debugMaximize(to) }
            // airbridge://debug/mirror_close?to=ID&out=/path.txt - close that phone's mirror window (writes its frame first).
            if url.path == "/mirror_close", let to {
                if let out = q.first(where: { $0.name == "out" })?.value {
                    try? (PhoneMirrorWindows.shared.debugFrame(to).map { NSStringFromRect($0) } ?? "none").write(toFile: out, atomically: true, encoding: .utf8)
                }
                PhoneMirrorWindows.shared.debugClose(to)
            }
            // airbridge://debug/notif_clear?title=USB%20debugging%20on - clear that phone notification, as a swipe does.
            if url.path == "/notif_clear", let t = q.first(where: { $0.name == "title" })?.value,
               let n = PhoneNotifCenter.shared.store.items.values.first(where: { $0.title == t }) {
                PhoneNotifCenter.shared.dismiss(n)
            }
            // airbridge://debug/action?to=ID&name=vol_up - a key-row action (volume, media…) sent to that device.
            if url.path == "/action", let peer, let name = q.first(where: { $0.name == "name" })?.value {
                PeerBus.shared.send(to: peer.id, ["t": "action", "name": name])
            }
            if url.path == "/mirror_tap", let peer,
               let x = Double(q.first(where: { $0.name == "x" })?.value ?? ""), let y = Double(q.first(where: { $0.name == "y" })?.value ?? "") {
                let b = Int(q.first(where: { $0.name == "b" })?.value ?? "") ?? 0 // 0 left, 1 right, 2 middle
                PeerBus.shared.send(to: peer.id, ["t": "ptr_abs", "x": x, "y": y])
                PeerBus.shared.send(to: peer.id, ["t": "ptr_btn", "b": b, "down": true])
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
                    PeerBus.shared.send(to: peer.id, ["t": "ptr_btn", "b": b, "down": false])
                }
            }
            // airbridge://debug/mirror_drag?to=ID&x0=&y0=&x1=&y1=&pre=0&ms=250&hold=800 - what a drag in the mirror window
            // sends (#30): press at (x0,y0), still for pre ms, moves at 120/s to (x1,y1) over ms, still for hold ms, release.
            if url.path == "/mirror_drag", let peer {
                let v = { (k: String, d: Double) in Double(q.first(where: { $0.name == k })?.value ?? "") ?? d }
                let (x0, y0, x1, y1) = (v("x0", 0.5), v("y0", 0.995), v("x1", 0.5), v("y1", 0.7))
                let (pre, ms, hold) = (v("pre", 0) / 1000, v("ms", 250), v("hold", 0))
                let steps = max(1, Int(ms / 8.33))
                PeerBus.shared.send(to: peer.id, ["t": "ptr_abs", "x": x0, "y": y0])
                PeerBus.shared.send(to: peer.id, ["t": "ptr_btn", "b": 0, "down": true])
                for i in 1...steps {
                    let f = Double(i) / Double(steps)
                    DispatchQueue.main.asyncAfter(deadline: .now() + pre + Double(i) * 0.00833) {
                        PeerBus.shared.send(to: peer.id, ["t": "ptr_abs", "x": x0 + (x1 - x0) * f, "y": y0 + (y1 - y0) * f])
                    }
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + pre + Double(steps) * 0.00833 + hold / 1000) {
                    PeerBus.shared.send(to: peer.id, ["t": "ptr_abs", "x": x1, "y": y1])
                    PeerBus.shared.send(to: peer.id, ["t": "ptr_btn", "b": 0, "down": false])
                }
            }
            // airbridge://debug/mirror_snapshot?out=/path.png - save the frame the mirror window shows last.
            if url.path == "/mirror_snapshot", let out = q.first(where: { $0.name == "out" })?.value,
               let pb = MirrorRenderer.lastFrame {
                let shownAt = MirrorRenderer.lastFrameAt
                try? String(format: "%.0f", shownAt * 1000).write(toFile: out + ".txt", atomically: true, encoding: .utf8)
                let ci = CIImage(cvPixelBuffer: pb)
                if let cg = CIContext().createCGImage(ci, from: ci.extent),
                   let png = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:]) {
                    try? png.write(to: URL(fileURLWithPath: out))
                }
            }
            // airbridge://debug/render_menu?out=/path.png - the menu bar window as an image (layout checks).
            if url.path == "/render_menu", let out = q.first(where: { $0.name == "out" })?.value {
                let open = q.first(where: { $0.name == "settings" })?.value == "1"
                let host = NSHostingView(rootView: MenuView(model: AppModel.shared, startWithSettingsOpen: open).background(Color(nsColor: .windowBackgroundColor)))
                host.appearance = NSAppearance(named: .darkAqua)
                let w = NSWindow(contentRect: NSRect(x: -4000, y: 0, width: 320, height: 900), styleMask: [.borderless], backing: .buffered, defer: false)
                w.contentView = host
                host.frame.size = host.fittingSize
                w.setContentSize(host.fittingSize)
                w.orderFrontRegardless()
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                    host.layoutSubtreeIfNeeded()
                    if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
                        host.cacheDisplay(in: host.bounds, to: rep)
                        if let png = rep.representation(using: .png, properties: [:]) { try? png.write(to: URL(fileURLWithPath: out)) }
                    }
                    w.orderOut(nil)
                }
            }
            // airbridge://debug/notif_dump?out=/path.txt - phone notifications the Mac holds now (test rigs).
            if url.path == "/notif_dump", let out = q.first(where: { $0.name == "out" })?.value {
                let lines = PhoneNotifCenter.shared.store.items.values.sorted { $0.ts < $1.ts }
                    .map { "\($0.app) | \($0.title) | \($0.text) | reply=\($0.canReply) | msgs=\($0.msgs.count)" }
                let calls = PhoneNotifCenter.shared.calls.values.map { "CALL \($0.state) | \($0.name ?? "-") | \($0.number ?? "-") | muted=\($0.muted) speaker=\($0.speaker) | can=\($0.can.sorted()) | route=\($0.route ?? "-") routes=\($0.routes.map { "\($0.id)\($0.computer ? "*" : "")" })" }
                try? (lines + calls).joined(separator: "\n").write(toFile: out, atomically: true, encoding: .utf8)
            }
            // airbridge://debug/call?op=answer|decline|end - the call panel's buttons for the current call.
            if url.path == "/call", let op = q.first(where: { $0.name == "op" })?.value,
               let c = PhoneNotifCenter.shared.calls.values.first {
                PhoneNotifCenter.shared.callAction(c, op)
            }
            // airbridge://debug/close_windows - ⌘W (performClose) on every open app window.
            if url.path == "/close_windows" {
                for w in NSApp.windows where AppWindows.isAppWindow(w) { w.performClose(nil) }
            }
            // airbridge://debug/fake_call?state=ringing|active|ended&name=Asha&label=Mobile - the call UI without a phone.
            if url.path == "/fake_call" { CallPanels.debugFakeCall(q) }
            // …/call_swipe?dx=-200 swipes the fake call's pill or banner; …/call_show brings it back (the menu bar row's click).
            if url.path == "/call_swipe" { CallPanels.debugSwipe(dx: Int32(q.first { $0.name == "dx" }?.value ?? "") ?? -200) }
            if url.path == "/call_show" { CallPanels.shared.showCall(phone: "debug-phone") }
            // airbridge://debug/fake_transfer?id=t1&phase=active|done|failed&done=…&total=…&dir=in|out&elapsed=22&name=… - a transfer
            // card without a transfer.
            if url.path == "/fake_transfer" {
                func v(_ k: String) -> String? { q.first { $0.name == k }?.value }
                let phase: TransferStatus.Phase = switch v("phase") {
                case "done": .done
                case "failed": .failed(tr("The connection stopped"))
                default: .active
                }
                let total = Int64(v("total") ?? "") ?? 1_073_741_824
                let done = Int64(v("done") ?? "") ?? total / 3
                AppModel.shared.updateTransfer(TransferStatus(
                    id: v("id") ?? "fake", direction: v("dir") == "out" ? .outgoing : .incoming, peerName: "V2404", fileCount: 1,
                    firstName: v("name") ?? "holiday.mov", total: total, done: phase == .done ? total : done, phase: phase,
                    bytesPerSec: phase == .active ? 44_000_000 : 0, elapsed: Double(v("elapsed") ?? "") ?? 0, peerId: "debug-phone"))
            }
            // airbridge://debug/hud_dump?out=/path.txt - the transfer cards (on screen / background) and where the panel is.
            if url.path == "/hud_dump", let out = q.first(where: { $0.name == "out" })?.value {
                let hud = TransferHUD.shared
                var lines = hud.cards.map { "\($0.transferKey ?? "-") \($0.background ? "background" : "screen") \($0.status.map(TransferText.finished) ?? "")" }
                if let p = NSApp.windows.first(where: { $0.accessibilityLabel() == "AirBridge transfers" }) {
                    lines.append("panel \(p.isVisible ? "visible" : "hidden") \(Int(p.frame.minX)) \(Int(p.frame.minY)) \(Int(p.frame.width)) \(Int(p.frame.height))")
                }
                lines.append("calls " + CallPanels.shared.board.calls.map { "\($0.phoneId):\($0.inBackground ? "background" : "screen")" }.joined(separator: " "))
                try? lines.joined(separator: "\n").write(toFile: out, atomically: true, encoding: .utf8)
            }
            // airbridge://debug/airweb?out=/path - opens AirWeb and writes its local link (127.0.0.1) to that file.
            if url.path == "/airweb", let out = q.first(where: { $0.name == "out" })?.value {
                AirWebWindow.shared.show()
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                    guard let sess = AirWebWindow.shared.session, sess.port != 0 else { return }
                    try? "http://127.0.0.1:\(sess.port)/?t=\(sess.token)".write(toFile: out, atomically: true, encoding: .utf8)
                }
            }
            // airbridge://debug/airweb_newlink?out=/path - a new link on purpose; writes the new local link to that file.
            if url.path == "/airweb_newlink", let sess = AirWebWindow.shared.session {
                sess.newLink()
                if let out = q.first(where: { $0.name == "out" })?.value {
                    try? "http://127.0.0.1:\(sess.port)/?t=\(sess.token)".write(toFile: out, atomically: true, encoding: .utf8)
                }
            }
            // airbridge://debug/airweb_close - closes only the window (AirWeb keeps running).
            if url.path == "/airweb_close" { AirWebWindow.shared.debugCloseWindow() }
            // airbridge://debug/airweb_add?file=/path - offer that file in the open AirWeb session (test rigs).
            if url.path == "/airweb_add", let f = q.first(where: { $0.name == "file" })?.value {
                AirWebWindow.shared.session?.add([URL(fileURLWithPath: f)])
            }
            // airbridge://debug/menu_snapshot?tab=phone - the menu panel with Settings open, drawn into ScreenTime/debug-menu.png.
            if url.path == "/menu_snapshot" {
                if let tab = q.first(where: { $0.name == "tab" })?.value { UserDefaults.standard.set(tab, forKey: "MenuSettingsTab") }
                let view = MenuView(model: AppModel.shared, startWithSettingsOpen: true, flat: true)
                    .background(Color(nsColor: .windowBackgroundColor)).environment(\.colorScheme, .dark)
                let r = ImageRenderer(content: view)
                r.scale = 1
                if let cg = r.cgImage, let folder = ScreenTimeShared.folder() {
                    try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent("debug-menu.png"))
                }
            }
            if url.path == "/screentime_close" { ScreenTimeWindow.shared.debugClose() }
            // airbridge://debug/notif_sample - sample notifications in the list; …/notif_snapshot[?light=1] - the list drawn into
            // ScreenTime/debug-notifs.png in the shared folder.
            if url.path == "/notif_sample" { PhoneNotifCenter.shared.debugInjectSamples() }
            // airbridge://debug/nc_dump?out=/path.txt - Notification Center's on-screen banners as Accessibility sees them.
            // airbridge://debug/nc_close?title=…&body=…&out=… - closes that banner the way a device's dismiss does.
            if url.path == "/nc_close", let out = q.first(where: { $0.name == "out" })?.value {
                let t = q.first(where: { $0.name == "title" })?.value ?? "", b = q.first(where: { $0.name == "body" })?.value ?? ""
                let ok = NotificationCenterAX.dismiss(title: t, body: b)
                try? "\(ok)".write(toFile: out, atomically: true, encoding: .utf8)
            }
            // airbridge://debug/nc_reply_test?out=… - posts a banner with Reply, then replies to it through Accessibility.
            if url.path == "/nc_reply_test", let out = q.first(where: { $0.name == "out" })?.value {
                let c = UNMutableNotificationContent()
                c.title = "Reply probe"; c.body = "Say something back"; c.categoryIdentifier = PhoneNotifCenter.categoryReply; c.userInfo = [PhoneNotifCenter.userInfoKey: "probe-1"]
                UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "probe-\(UUID().uuidString)", content: c, trigger: nil))
                let wait = Double(q.first(where: { $0.name == "wait" })?.value ?? "") ?? 1.5
                DispatchQueue.main.asyncAfter(deadline: .now() + wait) {
                    let before = NotificationCenterAX.dump()
                    let ok = NotificationCenterAX.reply(title: "Reply probe", body: tr("Say something back"), text: "hello from AirBridge")
                    try? "ok=\(ok) \(NotificationCenterAX.steps)\n\(before)\n--- after\n\(NotificationCenterAX.dump())".write(toFile: out, atomically: true, encoding: .utf8)
                }
            }
            if url.path == "/nc_list_dump", let out = q.first(where: { $0.name == "out" })?.value {
                let text = NotificationCenterAX.withListOpen { NotificationCenterAX.dump() } ?? "no clock"
                try? text.write(toFile: out, atomically: true, encoding: .utf8)
            }
            if url.path == "/unlock_state", let out = q.first(where: { $0.name == "out" })?.value {
                try? PhoneUnlocker.shared.debugState().write(toFile: out, atomically: true, encoding: .utf8)
            }
            if url.path == "/nc_dump", let out = q.first(where: { $0.name == "out" })?.value {
                let text = NotificationCenterAX.dump()
                DispatchQueue.global().async { try? text.write(toFile: out, atomically: true, encoding: .utf8) }
            }
            if url.path == "/notif_open" { PhoneNotifsWindow.shared.show() }
            if url.path == "/notif_close" { PhoneNotifsWindow.shared.debugClose() }
            // airbridge://debug/notif_frame?out=/path.txt - where the drop-down panel is and whether it shows.
            if url.path == "/notif_frame", let out = q.first(where: { $0.name == "out" })?.value {
                let p = NSApp.windows.first { $0 is NotifsPanel }
                try? "\(p.map { NSStringFromRect($0.frame) } ?? "none") visible=\(p?.isVisible ?? false) key=\(p?.isKeyWindow ?? false)".write(toFile: out, atomically: true, encoding: .utf8)
            }
            // …/notif_block_sample blocks the sample Instagram one; …/notif_unblock_samples removes sample blocks again.
            if url.path == "/notif_block_sample", let n = PhoneNotifCenter.shared.store.items.values.first(where: { $0.key == "s3" }) {
                PhoneNotifCenter.shared.block(n)
            }
            if url.path == "/notif_unblock_samples" {
                for b in PhoneNotifCenter.shared.blocks where b.pkg == "com.instagram.android" && b.title == "zoya.k" { PhoneNotifCenter.shared.unblock(b) }
            }
            if url.path == "/notif_snapshot" {
                let h = Double(q.first(where: { $0.name == "h" })?.value ?? "") ?? 0
                let view = PhoneNotifsView(center: PhoneNotifCenter.shared, model: AppModel.shared, flat: h == 0, topInset: 22)
                    .frame(width: PhoneNotifsWindow.phoneSize.width, height: h > 0 ? h : nil).environment(\.colorScheme, q.contains { $0.name == "light" } ? .light : .dark)
                let r = ImageRenderer(content: view)
                r.scale = 1
                if let cg = r.cgImage, let folder = ScreenTimeShared.folder() {
                    try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent("debug-notifs.png"))
                }
            }
            // airbridge://debug/hud_swipe?x=170&y=50&dx=-200 - a two-finger swipe on the transfer cards (panel content point).
            if url.path == "/hud_swipe" {
                func v(_ k: String) -> Double { Double(q.first { $0.name == k }?.value ?? "") ?? 0 }
                TransferHUD.shared.debugSwipe(at: CGPoint(x: v("x"), y: v("y")), dx: Int32(v("dx")))
            }
            // airbridge://debug/hud_snapshot - the transfer cards drawn into ScreenTime/debug-hud.png in the shared folder.
            if url.path == "/hud_snapshot" {
                let view = TransferHUDView(hud: TransferHUD.shared).frame(width: HUDPanelController.width)
                    .background(Color(white: 0.35)).environment(\.colorScheme, .dark)
                let r = ImageRenderer(content: view)
                r.scale = 2
                if let cg = r.cgImage, let folder = ScreenTimeShared.folder() {
                    try? NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent("debug-hud.png"))
                }
            }
            if url.path == "/screentime_snapshot" {
                ScreenTimeWindow.shared.debugSnapshot(range: q.first(where: { $0.name == "range" })?.value,
                                                      filter: q.first(where: { $0.name == "filter" })?.value,
                                                      expand: q.contains { $0.name == "expand" },
                                                      dark: q.first(where: { $0.name == "light" }) == nil,
                                                      back: Int(q.first(where: { $0.name == "back" })?.value ?? "") ?? 0)
            }
            // airbridge://debug/airweb_stop - closes AirWeb.
            if url.path == "/airweb_stop" { AirWebWindow.shared.stop() }
            // airbridge://debug/pro_setup?to=ID - the Pro Mirroring setup window.
            if url.path == "/pro_setup", let peer { ProMirrorSetupWindow.shared.show(peerId: peer.id, name: peer.name) }
            // airbridge://debug/phone_route?dev=speaker - the Audio menu's pick of one of the phone's routes.
            if url.path == "/phone_route", let dev = q.first(where: { $0.name == "dev" })?.value {
                CallAudio.shared.selectPhoneRoute(dev)
            }
            // airbridge://debug/update_go - presses "Update" on the card of a new version.
            if url.path == "/update_go" { Updater.shared.update() }
            // airbridge://debug/ignore_keys?secs=60 - keys from other devices do nothing here meanwhile (tests with real work open).
            if url.path == "/ignore_keys" { Injector.ignoreKeysUntil = Date().addingTimeInterval(Double(q.first(where: { $0.name == "secs" })?.value ?? "") ?? 60) }
            if url.path == "/drop_send", let peer, let f = q.first(where: { $0.name == "file" })?.value {
                TransferHUD.shared.queueSend([URL(fileURLWithPath: f)], to: peer)
            }
        #endif
        default:
            break
        }
    }

    func showTargetSelection() {
        if targetWindowController == nil {
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 350, height: 300),
                                  styleMask: [.titled, .closable], backing: .buffered, defer: false)
            window.title = tr("Send with AirBridge")
            window.isReleasedWhenClosed = false
            window.level = .floating
            window.collectionBehavior = [.managed, .moveToActiveSpace]
            window.contentViewController = NSHostingController(rootView: TargetSelectionView(model: AppModel.shared).wordsDirection())
            window.center()
            targetWindowController = NSWindowController(window: window)
        }
        NSApp.activate(ignoringOtherApps: true)
        if targetWindowController?.window?.isMiniaturized == true { targetWindowController?.window?.deminiaturize(nil) }
        targetWindowController?.showWindow(nil)
        targetWindowController?.window?.makeKeyAndOrderFront(nil)
    }

    func closeTargetSelection() { targetWindowController?.window?.close() }

    var isTargetSelectionVisible: Bool { targetWindowController?.window?.isVisible == true }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        // Phone notifications (§13): reply, open on phone, clear (synced to the phone), click = the list.
        if let id = response.notification.request.content.userInfo[PhoneNotifCenter.userInfoKey] as? String {
            let action = response.actionIdentifier
            let text = (response as? UNTextInputNotificationResponse)?.userText
            DispatchQueue.main.async {
                MainActor.assumeIsolated { PhoneNotifCenter.shared.handleResponse(id: id, action: action, text: text) }
            }
            completionHandler()
            return
        }
        let paths = response.notification.request.content.userInfo["filePaths"] as? [String] ?? []
        let urls = paths.map { URL(fileURLWithPath: $0) }
        if response.actionIdentifier == "SHOW_IN_FINDER" {
            NSWorkspace.shared.activateFileViewerSelecting(urls)
        } else if response.actionIdentifier == "OPEN_FILE" || response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            if urls.count == 1 { NSWorkspace.shared.open(urls[0]) } else { NSWorkspace.shared.activateFileViewerSelecting(urls) }
        }
        completionHandler()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        // Phone notifications stay in Notification Center after the banner, so clearing them there syncs back.
        if notification.request.content.userInfo[PhoneNotifCenter.userInfoKey] != nil {
            completionHandler([.banner, .list, .sound])
            return
        }
        completionHandler([.banner, .sound])
    }
}

@main
struct AirBridgeApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var model = AppModel.shared

    var body: some Scene {
        MenuBarExtra("AirBridge", image: "MenuBarIcon") {
            LanguageRoot { MenuView(model: model) }
        }
        .menuBarExtraStyle(.window)

        Window("AirBridge Display Arrangement", id: "arrangement") {
            DisplayArrangementView()
                .fixedSize()
                .environment(\.layoutDirection, .leftToRight) // where the devices really sit: never mirrored
        }
        .windowResizability(.contentSize)

        Window("Clipboard Filters", id: "filters") {
            ClipboardFiltersView()
                .frame(minWidth: 400, minHeight: 300)
        }
        .windowResizability(.contentSize)
    }
}

/// Paired devices that said they are a TV (`hello.form` / mDNS `form` = "tv", protocol §3.1, #52), by id, so they show as a
/// TV while offline too. `plat` stays "android" for them, so nothing else treats them differently.
nonisolated enum DeviceForm {
    private static let key = "tvPeers"
    static func note(_ id: String, form: String?) {
        let tv = form == "tv"
        var s = Set(UserDefaults.standard.stringArray(forKey: key) ?? [])
        guard s.contains(id) != tv else { return }
        if tv { s.insert(id) } else { s.remove(id) }
        UserDefaults.standard.set(Array(s), forKey: key)
    }
    static func isTV(_ id: String?) -> Bool {
        guard let id, !id.isEmpty else { return false }
        return (UserDefaults.standard.stringArray(forKey: key) ?? []).contains(id)
    }
}

func platformIcon(_ plat: String, id: String? = nil) -> String {
    if DeviceForm.isTV(id) { return "tv" }
    switch plat {
    case "android", "ios": return "iphone"
    case "macos": return "laptopcomputer"
    case "windows", "linux": return "desktopcomputer"
    default: return "questionmark.circle"
    }
}

func platformName(_ plat: String, id: String? = nil) -> String {
    if DeviceForm.isTV(id) { return "Android TV" }
    switch plat {
    case "android": return "Android"
    case "ios": return "iOS"
    case "macos": return "Mac"
    case "windows": return "Windows"
    case "linux": return "Linux"
    default: return plat.isEmpty ? tr("unknown device") : plat
    }
}

func formatBytes(_ n: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: n, countStyle: .file)
}

/// Design tokens: neutral graphite with one calm blue accent (same as the phone app), 4/8/16 spacing, 8–12 pt radii.
/// Surfaces use system materials so the menu follows light/dark mode with native contrast.
enum Theme {
    static let accent = Color(red: 0x5B / 255, green: 0x9D / 255, blue: 0xFF / 255)
    static let destructive = Color(red: 0xEF / 255, green: 0x44 / 255, blue: 0x44 / 255)
    static let radius: CGFloat = 10
    static let xs: CGFloat = 4, sm: CGFloat = 8, md: CGFloat = 16
    static let motion = Animation.easeOut(duration: 0.18)
}

/// "483920" → "483 920".
func spacedDigits(_ c: String) -> String { c.count == 6 ? "\(c.prefix(3)) \(c.suffix(3))" : c }

/// Full-width menu row with a hover highlight.
struct MenuRowButtonStyle: ButtonStyle {
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Theme.sm)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: 6)
                .fill(Color.primary.opacity(configuration.isPressed ? 0.14 : (hovering ? 0.08 : 0))))
            .onHover { h in
                if reduceMotion { hovering = h } else { withAnimation(Theme.motion) { hovering = h } }
            }
    }
}

/// A row that opens and closes what is under it: the whole row is the button, not just the chevron
/// (SwiftUI's `DisclosureGroup` in a menu bar window only reacts to a tap on its small chevron).
struct ExpandRow<Label: View, Content: View>: View {
    @Binding var isExpanded: Bool
    var highlight = true
    /// The highlight reaches the menu's edges (a row inside padded content).
    var bleed = false
    @ViewBuilder var label: () -> Label
    @ViewBuilder var content: () -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                if reduceMotion { isExpanded.toggle() } else { withAnimation(Theme.motion) { isExpanded.toggle() } }
            } label: {
                HStack(spacing: 6) {
                    label()
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(isExpanded ? 90 : 0))
                }
            }
            .buttonStyle(ExpandRowStyle(highlight: highlight))
            .padding(.horizontal, bleed ? -Theme.sm : 0)
            .accessibilityAddTraits(.isHeader)
            .accessibilityValue(isExpanded ? tr("Expanded") : tr("Collapsed"))
            if isExpanded {
                content()
                    .transition(.opacity)
            }
        }
    }
}

/// Full-width hover highlight for [ExpandRow] (the plain-row look of [MenuRowButtonStyle], without its padding
/// when the row sits in a card that already has some).
struct ExpandRowStyle: ButtonStyle {
    var highlight = true
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Theme.sm)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: 6)
                .fill(Color.primary.opacity(highlight ? (configuration.isPressed ? 0.14 : (hovering ? 0.08 : 0)) : 0)))
            .onHover { h in
                if reduceMotion { hovering = h } else { withAnimation(Theme.motion) { hovering = h } }
            }
    }
}

/// A square, quiet action button for the menu's action bar.
struct ActionTile: View {
    let title: String
    let icon: String
    @State private var hovering = false
    var body: some View {
        VStack(spacing: 5) {
            Image(systemName: icon).font(.system(size: 17, weight: .regular)).frame(height: 20)
            Text(title).font(.caption).lineLimit(1).minimumScaleFactor(0.8)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 9)
        .background(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(hovering ? 0.10 : 0.06)))
        .contentShape(RoundedRectangle(cornerRadius: 9))
        .onHover { hovering = $0 }
    }
}

struct SectionHeader: View {
    let title: String
    var body: some View {
        Text(title.uppercased())
            .font(.caption2.weight(.semibold))
            .foregroundStyle(.secondary)
            .tracking(0.6)
            .accessibilityAddTraits(.isHeader)
    }
}

struct MenuView: View {
    @ObservedObject var model: AppModel
    /// Test rigs only (airbridge://debug/render_menu?settings=1): start with Settings open.
    var startWithSettingsOpen = false
    /// Debug snapshots only: draw the panel without its scroll view, Settings open.
    var flat = false
    @Environment(\.openWindow) private var openWindow
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var showPairing = false
    @State private var showMirrorPick = false
    @State private var showHosts = false
    @State private var showSettings = false
    @AppStorage(DropSettings.dockEnabledKey) private var dockEnabled = true
    @AppStorage(DropSettings.autoHideKey) private var autoHideCards = true
    @AppStorage(MacScreenshots.enabledKey) private var screenshotsToClipboard = false
    @AppStorage(Updater.checkKey) private var updateCheck = true
    @AppStorage(PeerManager.forgetInactiveKey) private var forgetInactive = false
    @ObservedObject private var updater = Updater.shared
    @ObservedObject private var phoneNotifs = PhoneNotifCenter.shared
    @ObservedObject private var airWeb = AirWebWindow.shared
    @ObservedObject private var hud = TransferHUD.shared
    @State private var renaming = false
    @State private var draftName = ""
    @AppStorage(PhoneNotifSettings.showNotifsKey) private var showPhoneNotifs = true
    @AppStorage(MacNotifSource.shareKey) private var shareMacNotifs = true
    @AppStorage(PhoneNotifSettings.showCallsKey) private var showPhoneCalls = true
    @AppStorage(PhoneNotifSettings.soundsKey) private var phoneSounds = true
    @AppStorage(DevicePowerSources.showKey) private var showPhoneBattery = true
    @AppStorage(ScreenTimeHub.trackKey) private var trackScreenTime = true
    /// Which Settings tab is showing (remembered).
    @AppStorage("MenuSettingsTab") private var settingsTab = SettingsTab.general.rawValue
    /// The panel's natural height, so it can scroll instead of running off a short screen.
    @State private var contentHeight: CGFloat = 0

    var body: some View {
        // The panel sizes to its content, but never taller than the screen: past that it scrolls.
        let limit = max(320, (NSScreen.main?.visibleFrame.height ?? 900) - 24)
        if flat {
            panel
        } else {
        ScrollView(.vertical) {
            panel
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .scrollIndicators(contentHeight > limit ? .automatic : .hidden)
        .frame(width: 320, height: contentHeight > 0 ? min(contentHeight, limit) : nil)
        }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 12) {
            header

            renameRow

            UpdateCard()

            if let session = airWeb.session { AirWebRunningRow(session: session) }

            ActiveCallsMenuSection()

            if let status = model.controlStatus { controlBanner(status) }
            if model.inputNotAllowed && !model.devices.isEmpty { accessibilityBanner }

            ForEach(model.pairPrompts) { PairPromptCard(prompt: $0, model: model, compact: true) }

            devicesSection

            // Every transfer card, on screen or swiped away; a click brings its card back.
            if !hud.cards.isEmpty {
                VStack(alignment: .leading, spacing: Theme.sm) {
                    SectionHeader(title: tr("Transfers"))
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(hud.cards) { TransferListRow(card: $0, hud: hud) }
                    }
                    .buttonStyle(MenuRowButtonStyle())
                    .padding(.horizontal, -Theme.sm)
                }
            }

            if let notice = model.noticeText {
                Label(notice, systemImage: "exclamationmark.circle")
                    .font(.caption)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }

            // Pairing opens in place (from "Add device" or when nothing is paired yet).
            if showPairing {
                VStack(alignment: .leading, spacing: Theme.sm) {
                    HStack {
                        SectionHeader(title: tr("Add a device"))
                        Spacer()
                        Button { showPairing = false } label: { Image(systemName: "xmark").font(.caption) }
                            .buttonStyle(.borderless).accessibilityLabel(tr("Close"))
                    }
                    pairingSection
                    ExpandRow(isExpanded: $showHosts, bleed: true) {
                        Text(tr("Connect by address")).font(.callout)
                    } content: {
                        hostsSection
                    }
                }
            }

            actionBar

            HStack(spacing: 6) {
                Button { openAndFront("arrangement", title: "AirBridge Display Arrangement") } label: {
                    ToolPill(title: tr("Displays"), icon: "rectangle.3.group")
                }
                .help(tr("Arrange where your devices sit around this screen"))
                Button { openAndFront("filters", title: tr("Clipboard Filters")) } label: {
                    ToolPill(title: tr("Clipboard"), icon: "line.3.horizontal.decrease.circle")
                }
                .help(tr("Clipboard filters: choose what clipboard content is shared"))
                Button { ScreenTimeWindow.shared.show() } label: {
                    ToolPill(title: tr("Screen Time"), icon: "hourglass")
                }
                .help(tr("Screen time on every device, day by day"))
            }
            .buttonStyle(.plain)

            if showMirrorPick && connectedPhones.count > 1 {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(connectedPhones) { p in
                        Button { showMirrorPick = false; mirror(p) } label: { Label(p.name, systemImage: DeviceForm.isTV(p.id) ? "tv" : "iphone.gen3") }
                    }
                }
                .buttonStyle(MenuRowButtonStyle())
                .padding(.horizontal, -Theme.sm)
            }

            Divider()

            VStack(alignment: .leading, spacing: 0) {
                ExpandRow(isExpanded: Binding(get: { showSettings || flat }, set: { showSettings = $0 })) {
                    Label(tr("Settings"), systemImage: "gearshape")
                } content: {
                    settingsList.padding(.horizontal, Theme.sm)
                }
                HStack(spacing: Theme.sm) {
                    Button { NSApplication.shared.terminate(nil) } label: {
                        Label(tr("Quit AirBridge"), systemImage: "power")
                    }
                    .keyboardShortcut("q")
                    Text("AirBridge \(updater.currentVersion)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .fixedSize()
                        .padding(.trailing, Theme.sm)
                }
            }
            .buttonStyle(MenuRowButtonStyle())
            .padding(.horizontal, -Theme.sm)
        }
        .padding(Theme.md)
        .frame(width: 320)
        .animation(reduceMotion ? nil : Theme.motion, value: model.controlStatus)
        .animation(reduceMotion ? nil : Theme.motion, value: model.pairPrompts)
        .onAppear {
            ScreenTimeHub.shared.pullNow() // someone opened the menu: fresh screen time for the widget
            if model.devices.isEmpty { showPairing = true }
            if startWithSettingsOpen { showSettings = true }
            model.refreshScreenCapture()
        }
    }

    /// Connected Android phones (whether or not their AirBridge can show its screen yet).
    private var connectedPhones: [PeerInfo] { model.readyPeers.filter { $0.platform == "android" } }

    /// Files for an iPhone. One that is asleep is woken and collects them (§17).
    private func sendFiles(to d: DeviceRow) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.prompt = tr("Send")
        panel.message = tr("Send to {0}", d.name)
        NSApp.activate(ignoringOtherApps: true)
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }
        if !d.connected { model.notice(tr("{0} gets it as soon as it wakes up", d.name)) }
        WakeLink.shared.holdFiles(panel.urls, for: d.id, cleanup: nil)
    }

    /// Mirror [p], or explain why it can't be mirrored yet (an older AirBridge on the phone).
    private func mirror(_ p: PeerInfo) {
        if PhoneMirrorHub.canMirror(p) || ProMirrorHub.isSetUp(p.id) { PhoneMirrorWindows.shared.show(p) }
        else { model.notice(tr("Update AirBridge on {0} to mirror its screen", p.name)) }
    }

    /// The three things people do most, one tap each.
    private var actionBar: some View {
        HStack(spacing: Theme.sm) {
            let phones = connectedPhones
            // Only TVs connected (#52): say TV.
            let tvs = !phones.isEmpty && phones.allSatisfy { DeviceForm.isTV($0.id) }
            Button {
                if phones.count == 1, let p = phones.first { mirror(p) } else { showMirrorPick.toggle() }
            } label: { ActionTile(title: tvs ? tr("Mirror TV") : tr("Mirror phone"), icon: tvs ? "tv" : "iphone.gen3") }
                .buttonStyle(.plain)
                .disabled(phones.isEmpty)
                .opacity(phones.isEmpty ? 0.45 : 1)
                .help(phones.isEmpty ? tr("Connect a phone to mirror it") : (tvs ? tr("Show the TV's screen in a window") : tr("Show your phone's screen in a window")))
            Button { AirWebWindow.shared.show() } label: { ActionTile(title: "AirWeb", icon: "qrcode.viewfinder") }
                .buttonStyle(.plain)
                .help(tr("Send files to a phone or computer without the app"))
            // Phone notifications (§13): only once a phone that can send them is connected or some are listed.
            if !phoneNotifs.sourcePhones.isEmpty || phoneNotifs.store.count > 0 {
                Button { PhoneNotifsWindow.shared.show() } label: {
                    ActionTile(title: tr("Notifications"), icon: phoneNotifs.unseen > 0 ? "bell.badge" : "bell")
                        .overlay(alignment: .topTrailing) {
                            if phoneNotifs.unseen > 0 {
                                Text(phoneNotifs.unseen > 99 ? "99+" : "\(phoneNotifs.unseen)")
                                    .font(.system(size: 9, weight: .semibold).monospacedDigit())
                                    .padding(.horizontal, 5).padding(.vertical, 1)
                                    .background(Capsule().fill(Color.primary.opacity(0.75)))
                                    .foregroundStyle(Color(nsColor: .windowBackgroundColor))
                                    .padding(5)
                                    .transition(.scale.combined(with: .opacity))
                                    .accessibilityLabel(tr("{0} new", phoneNotifs.unseen))
                            }
                        }
                }
                .buttonStyle(.plain)
                .help(tr("Your phone's notifications"))
                .transition(.opacity)
            }
            Button { showPairing.toggle() } label: { ActionTile(title: tr("Add device"), icon: "plus") }
                .buttonStyle(.plain)
        }
        .animation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.8), value: phoneNotifs.unseen)
    }

    /// Everything that's set once and rarely touched again, in three short tabs so the panel stays on screen.
    private var settingsList: some View {
        let tab = SettingsTab(rawValue: settingsTab) ?? .general
        return VStack(alignment: .leading, spacing: 0) {
            SettingsTabs(selection: $settingsTab)
                .padding(.top, Theme.sm)
                .padding(.bottom, Theme.xs)
            switch tab {
            case .general:
                dropSettingsSection
                if !model.screenCaptureAllowed {
                    Button { model.requestScreenCapture() } label: {
                        Label(tr("Let phones show this Mac's screen…"), systemImage: "rectangle.on.rectangle")
                    }
                }
                Divider().padding(.vertical, Theme.xs)
                HotkeySettingsRow()
            case .computers: castKeyboardSection
            case .phone: phoneSettingsSection
            case .screenTime: screenTimeSettingsSection
            }
        }
        .buttonStyle(MenuRowButtonStyle())
    }

    /// Connected phones that can show their screen here (§8.7, phone as source).
    private var mirrorablePhones: [PeerInfo] { model.readyPeers.filter(PhoneMirrorHub.canMirror) }

    // MARK: Header & status

    private var header: some View {
        HStack(alignment: .firstTextBaseline) {
            Text("AirBridge").font(.headline)
            Spacer()
            if let ip = model.localIP, let port = model.port {
                Label("\(ip):\(String(port))", systemImage: "wifi")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .accessibilityLabel(tr("Listening on {0} port {1}", ip, String(port)))
            } else {
                Label(tr("Starting…"), systemImage: "hourglass").font(.caption2).foregroundStyle(.secondary)
            }
        }
    }

    /// This Mac's name as other devices see it: the whole row is the button, a pencil says so.
    @ViewBuilder private var renameRow: some View {
        if renaming {
            HStack(spacing: Theme.sm) {
                TextField(tr("Name"), text: $draftName)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit(commitRename)
                Button(tr("Save"), action: commitRename)
                    .controlSize(.small)
                    .disabled(draftName.trimmingCharacters(in: .whitespaces).isEmpty)
                Button(tr("Cancel")) { renaming = false }
                    .controlSize(.small)
            }
        } else {
            Button {
                draftName = model.deviceName
                renaming = true
            } label: {
                HStack(spacing: 10) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.primary.opacity(0.07))
                        Image(systemName: "laptopcomputer").font(.system(size: 12.5, weight: .medium)).foregroundStyle(.secondary)
                    }
                    .frame(width: 26, height: 26)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(model.deviceName).font(.callout).lineLimit(1)
                        Text(tr("How your other devices see this Mac")).font(.caption2).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 8)
                    Image(systemName: "pencil").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: Theme.radius).fill(Color.primary.opacity(0.05)))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(tr("Rename this Mac"))
            .accessibilityLabel(tr("This Mac is called {0}. Rename", model.deviceName))
        }
    }

    private func commitRename() {
        let n = draftName.trimmingCharacters(in: .whitespaces)
        if !n.isEmpty, n != model.deviceName { PeerManager.shared.rename(to: n) }
        renaming = false
    }

    /// The pointer can't cross until Accessibility is allowed (Controller.noteRefused). The button asks macOS (which adds
    /// AirBridge to the list) and opens the right page of System Settings.
    private var accessibilityBanner: some View {
        VStack(alignment: .leading, spacing: Theme.sm) {
            HStack(alignment: .top, spacing: Theme.sm) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.title3)
                    .foregroundStyle(.orange)
                    .frame(width: 24)
                Text(tr("Allow AirBridge in Accessibility, or the pointer can't go to your other devices."))
                    .font(.callout.weight(.medium))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            Button(tr("Open Accessibility Settings")) {
                _ = AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)
                if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") { NSWorkspace.shared.open(u) }
            }
            .controlSize(.small)
            .padding(.leading, 24 + Theme.sm)
        }
        .padding(Theme.sm + 2)
        .background(RoundedRectangle(cornerRadius: Theme.radius).fill(Color.orange.opacity(0.12)))
        .overlay(RoundedRectangle(cornerRadius: Theme.radius).strokeBorder(Color.orange.opacity(0.35)))
        .accessibilityElement(children: .contain)
        .transition(.opacity)
    }

    private func controlBanner(_ text: String) -> some View {
        let controlled = model.controlRole == "controlled"
        return HStack(spacing: Theme.sm) {
            Image(systemName: controlled ? "hand.raised.fill" : "cursorarrow.motionlines")
                .font(.title3)
                .foregroundStyle(Theme.accent)
                .frame(width: 24)
            Text(text)
                .font(.callout.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(Theme.sm + 2)
        .background(RoundedRectangle(cornerRadius: Theme.radius).fill(Theme.accent.opacity(0.14)))
        .overlay(RoundedRectangle(cornerRadius: Theme.radius).strokeBorder(Theme.accent.opacity(0.35)))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.updatesFrequently)
        .transition(.opacity)
    }

    // MARK: Devices

    private var devicesSection: some View {
        VStack(alignment: .leading, spacing: Theme.sm) {
            SectionHeader(title: tr("Devices"))
            if model.devices.isEmpty {
                Text(tr("No devices yet. Use Add device below."))
                    .font(.caption).foregroundStyle(.secondary)
            }
            ForEach(model.devices) { d in deviceRow(d) }
            if let offer = model.staleOffer { staleBanner(offer) }
        }
    }

    /// Entries left behind by earlier installs of a device that is connected now: the user decides, nothing is guessed.
    private func staleBanner(_ offer: StaleOffer) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(offer.ids.count == 1
                 ? tr("1 older entry named “{0}” may be an earlier install of this device.", offer.name)
                 : tr("{0} older entries named “{1}” may be earlier installs of this device.", offer.ids.count, offer.name))
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                Button(tr("Remove old")) { PeerManager.shared.resolveStale(offer, remove: true) }
                Button(tr("Keep")) { PeerManager.shared.resolveStale(offer, remove: false) }
            }
            .controlSize(.small)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Theme.radius).fill(Color.primary.opacity(0.05)))
        .accessibilityElement(children: .contain)
    }

    private func deviceRow(_ d: DeviceRow) -> some View {
        let lease: String? = model.controlPeer == d.id
            ? (model.controlRole == "controlled" ? tr("Controlling this Mac") : (model.controlRole == "controlling" ? tr("Under control") : nil))
            : nil
        return HStack(spacing: 10) {
            ZStack(alignment: .bottomTrailing) {
                Image(systemName: platformIcon(d.plat, id: d.id))
                    .font(.system(size: 18))
                    .frame(width: 28, height: 28)
                    .foregroundStyle(d.connected ? .primary : .secondary)
                Circle()
                    .fill(d.connected ? Theme.accent : Color.secondary.opacity(0.5))
                    .frame(width: 8, height: 8)
                    .overlay(Circle().strokeBorder(.background, lineWidth: 1.5))
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(d.name).lineLimit(1)
                HStack(spacing: Theme.xs) {
                    Text(d.connected ? tr("Connected") : (d.status ?? tr("Not connected")))
                        .foregroundStyle(d.connected ? Theme.accent : .secondary)
                    if let lease {
                        Text("·").foregroundStyle(.secondary)
                        Text(lease).foregroundStyle(.primary)
                    }
                }
                .font(.caption2)
                .lineLimit(1)
            }
            Spacer()
            Menu {
                if let pc = model.readyPeers.first(where: { $0.id == d.id && PhoneMirrorHub.canShowScreen($0) }) {
                    Button(tr("Show Screen")) { PhoneMirrorWindows.shared.show(pc) } // see and control it (#18)
                    Divider()
                }
                if d.plat == "ios" {
                    if d.connected || WakeLink.shared.reachable().contains(d.id) { Button(tr("Send Files…")) { sendFiles(to: d) } }
                    // Apple's own app mirrors an iPhone better than any other can, when it is set up.
                    if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.ScreenContinuity") {
                        Button(tr("Open iPhone Mirroring")) { NSWorkspace.shared.openApplication(at: url, configuration: .init()) }
                    }
                    Divider()
                }
                if let phone = connectedPhones.first(where: { $0.id == d.id }) {
                    Button(tr("Mirror Screen")) { mirror(phone) }
                    if PhoneUnlocker.shared.canOffer(phone.id) { // §16
                        Button(tr("Unlock with Touch ID")) {
                            PhoneUnlocker.shared.unlock(peerId: phone.id, phoneName: phone.name) { o in
                                if let t = PhoneUnlocker.text(o, phone: phone.name) { AppModel.shared.notice(t) }
                            }
                        }
                    }
                    Button(ProMirrorHub.isSetUp(phone.id) ? tr("Pro Mirroring…") : tr("Set Up Pro Mirroring…")) {
                        ProMirrorSetupWindow.shared.show(peerId: phone.id, name: phone.name)
                    }
                    Divider()
                }
                Toggle(tr("Sync Clipboard"), isOn: Binding(
                    get: { !d.clipboardOff },
                    set: { on in
                        PeerStore.shared.setClipboardOff(!on, for: d.id)
                        PeerManager.shared.refreshUI()
                    }
                ))
                if d.connected {
                    Button(tr("Disconnect")) { PeerManager.shared.disconnect(peerId: d.id) }
                } else if d.outbound {
                    Button(tr("Connect")) { PeerManager.shared.connect(peerId: d.id) }
                }
                Divider()
                Button(tr("Forget Device"), role: .destructive) { PeerManager.shared.forget(peerId: d.id) }
            } label: {
                Image(systemName: "ellipsis.circle").font(.system(size: 15))
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel(tr("Options for {0}", d.name))
        }
        .accessibilityElement(children: .contain)
    }

    // MARK: Pairing

    private var pairingSection: some View {
        VStack(spacing: Theme.sm) {
            if !model.allowPairing {
                Text(tr("New pairings are turned off")).font(.caption).foregroundStyle(.secondary)
            } else {
                if let qr = model.qrImage {
                    Image(nsImage: qr)
                        .interpolation(.high)
                        .resizable()
                        .frame(width: 208, height: 208)
                        .padding(Theme.sm)
                        .background(RoundedRectangle(cornerRadius: Theme.radius).fill(.white))
                        .accessibilityLabel(tr("Pairing QR code"))
                }
                Text(tr("Pair from your phone or PC"))
                    .font(.callout.weight(.semibold))
                Text(tr("Scan this code in the AirBridge app, or pick this Mac from its device list. Both screens then show the same 6 digits to confirm."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                if model.pairingLocked {
                    Label(tr("Too many failed attempts, pairing paused for a minute"), systemImage: "lock")
                        .font(.caption).foregroundStyle(.orange)
                }
            }
            Toggle(tr("Allow new pairings"), isOn: Binding(
                get: { model.allowPairing },
                set: { Pairing.shared.setAllowPairing($0) }))
                .toggleStyle(.switch).controlSize(.small)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, Theme.sm)
    }

    private var hostsSection: some View {
        VStack(alignment: .leading, spacing: Theme.sm) {
            if model.hosts.isEmpty {
                HStack(spacing: Theme.sm) {
                    ProgressView().controlSize(.small)
                    Text(tr("Looking for AirBridge computers…")).font(.caption).foregroundStyle(.secondary)
                }
            }
            ForEach(model.hosts) { h in
                HStack(spacing: 10) {
                    Image(systemName: platformIcon(h.plat, id: h.id)).frame(width: 28)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(h.name).lineLimit(1)
                        Text(h.status ?? platformName(h.plat, id: h.id)).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                    }
                    Spacer()
                    Button(tr("Pair")) { PeerManager.shared.pairConfirm(hostId: h.id) }
                        .controlSize(.small)
                        .disabled(h.status != nil && model.pairPrompts.contains { !$0.incoming && $0.peerName == h.name })
                        .accessibilityLabel(tr("Pair with {0}", h.name))
                }
            }
        }
        .padding(.vertical, Theme.xs)
    }

    private var dropSettingsSection: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            SettingToggleRow(icon: "tray.and.arrow.down", title: tr("Drop dock"),
                             hint: tr("Drag files to the menu bar icon to send them"), isOn: $dockEnabled)
            SettingToggleRow(icon: "camera.viewfinder", title: tr("Screenshots to clipboard"),
                             hint: tr("Copy saved screenshots to the clipboard automatically"), isOn: $screenshotsToClipboard)
                .onChange(of: screenshotsToClipboard) { _, _ in MacScreenshots.shared.settingChanged() }
            SettingToggleRow(icon: "clock.arrow.circlepath", title: tr("Tidy up finished transfers"),
                             hint: tr("Hide their cards after 5 seconds"), isOn: $autoHideCards)
                .onChange(of: autoHideCards) { TransferHUD.shared.settingsChanged() }
            TransferCornerRow()
            SettingToggleRow(icon: "arrow.down.circle", title: tr("Tell me about new versions"),
                             hint: tr("Looks when AirBridge starts. Nothing about you or this Mac is sent"), isOn: $updateCheck)
                .onChange(of: updateCheck) { updateCheck ? Updater.shared.look() : Updater.shared.later() }
            SettingActionRow(icon: "arrow.triangle.2.circlepath", title: tr("Check for updates"),
                             hint: updater.said.isEmpty ? "AirBridge \(updater.currentVersion)" : updater.said,
                             action: tr("Check now")) { updater.check() }
            SettingToggleRow(icon: "power", title: tr("Open at login"), hint: tr("Phones reconnect and screen time counts from the start"),
                             isOn: Binding(get: { LoginItem.isOn }, set: { LoginItem.set($0) }))
            SettingToggleRow(icon: "calendar.badge.minus", title: tr("Forget inactive devices after 30 days"),
                             hint: tr("Removes paired devices that haven't connected in a month"), isOn: $forgetInactive)
                .onChange(of: forgetInactive) { _, on in if on { PeerManager.shared.sweepInactive() } }
            LanguageRow()
            SettingActionRow(icon: "keyboard", title: tr("Tips and shortcuts"), hint: tr("What AirBridge can do, and the keys for it"),
                             action: tr("Open")) { TipsWindow.shared.show() }
            SettingActionRow(icon: "checklist", title: tr("Set up AirBridge"), hint: tr("Permissions, widgets and pairing, step by step"),
                             action: tr("Open")) { SetupGuideWindow.shared.show() }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, Theme.xs)
    }

    /// Phone notifications and calls (§13). The phone has its own switches; these decide what this Mac shows.
    @AppStorage("castCaptureKeyboard") private var castCapture = true
    @AppStorage("castKeyStyle") private var castKeyStyle = "home"

    /// Another computer's screen in a window: how this Mac's keyboard works there.
    private var castKeyboardSection: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            SettingToggleRow(icon: "keyboard", title: tr("Capture keyboard in full screen"),
                             hint: tr("⌘Tab, ⌘Space and every shortcut go to the computer you're controlling"), isOn: $castCapture)
            SettingToggleRow(icon: "command", title: tr("Shortcuts like this Mac"),
                             hint: tr("⌘C copies on Windows and Linux too; off: keys as printed"),
                             isOn: Binding(get: { castKeyStyle == "home" }, set: { castKeyStyle = $0 ? "home" : "printed" }))
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, Theme.xs)
    }

    private var phoneSettingsSection: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            SettingToggleRow(icon: "bell.badge", title: tr("Phone notifications"), hint: tr("Show them on this Mac"), isOn: $showPhoneNotifs)
            SettingToggleRow(icon: "bell.and.waves.left.and.right", title: tr("This Mac's notifications"),
                             hint: MacNotifSource.readable ? tr("Show them on your other computers") : tr("Show them on your other computers (needs Full Disk Access)"),
                             isOn: $shareMacNotifs)
                .onChange(of: shareMacNotifs) { _, _ in MacNotifSource.shared.settingsChanged() }
            SettingToggleRow(icon: "phone", title: tr("Phone calls"), hint: tr("See and answer calls here"), isOn: $showPhoneCalls)
            RingModeSetting().disabled(!showPhoneCalls).opacity(showPhoneCalls ? 1 : 0.45)
            SettingToggleRow(icon: "speaker.wave.2", title: tr("Sounds"), hint: tr("Play a sound for phone notifications"),
                             isOn: $phoneSounds, enabled: showPhoneNotifs || showPhoneCalls)
            SettingToggleRow(icon: "battery.75percent", title: tr("Phone battery"), hint: tr("List it in the Batteries widget"),
                             isOn: $showPhoneBattery)
                .onChange(of: showPhoneBattery) { _, _ in DevicePowerSources.shared.refresh() }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, Theme.xs)
    }

    /// This Mac's screen time for the AirBridge widget and page.
    private var screenTimeSettingsSection: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            SettingToggleRow(icon: "hourglass", title: tr("This Mac's screen time"), hint: tr("Count it for the AirBridge widget"),
                             isOn: $trackScreenTime)
                .onChange(of: trackScreenTime) { _, _ in LocalScreenTime.shared.settingChanged() }
            SettingActionRow(icon: "clock.arrow.circlepath", title: tr("This Mac's past screen time"),
                             hint: LocalScreenTime.shared.historyAvailable ? tr("Read from macOS's own records") : tr("Needs Full Disk Access to fill in the whole day"),
                             action: LocalScreenTime.shared.historyAvailable ? tr("On") : tr("Turn on")) {
                if !LocalScreenTime.shared.historyAvailable,
                   let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles") {
                    NSWorkspace.shared.open(url)
                }
                LocalScreenTime.shared.refreshHistory(force: true)
            }
            SettingActionRow(icon: "chart.bar.xaxis", title: tr("Screen Time"), hint: tr("Every device, day by day"), action: tr("Open")) {
                ScreenTimeWindow.shared.show()
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, Theme.xs)
    }

    private func openAndFront(_ id: String, title: String) {
        openWindow(id: id)
        let focus = {
            NSApp.activate(ignoringOtherApps: true)
            if let window = NSApplication.shared.windows.first(where: { $0.identifier?.rawValue == id || $0.title == title }) {
                if window.isMiniaturized { window.deminiaturize(nil) }
                window.collectionBehavior = [.managed, .moveToActiveSpace]
                window.makeKeyAndOrderFront(nil)
            }
        }
        DispatchQueue.main.async(execute: focus)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: focus)
    }
}

// MARK: - Confirm-mode pairing prompt

/// Accept/Reject (incoming) or Confirm/Cancel (outgoing) card. Used in the menu and in the floating panel.
/// The app's language, at once and whatever the Mac's own is. Change opens the searchable list in place, under the row.
struct LanguageRow: View {
    @ObservedObject private var language = Language.shared
    @State private var open = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            SettingActionRow(icon: "globe", title: tr("Language"), hint: Language.name(language.chosen),
                             action: open ? tr("Done") : tr("Change")) { open.toggle() }
            if open {
                LanguagePicker(onDone: { open = false })
                    .padding(.horizontal, Theme.xs)
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .animation(reduceMotion ? nil : Theme.motion, value: open)
    }
}

struct PairPromptCard: View {
    let prompt: PairPrompt
    @ObservedObject var model: AppModel
    var compact = false

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? Theme.sm : 12) {
            HStack(spacing: Theme.sm) {
                Image(systemName: platformIcon(prompt.peerPlat))
                    .font(.system(size: compact ? 16 : 22))
                    .foregroundStyle(Theme.accent)
                    .frame(width: compact ? 22 : 30)
                Text(title)
                    .font(compact ? .callout.weight(.semibold) : .headline)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(spacedDigits(prompt.digits))
                .font(.system(size: compact ? 26 : 34, weight: .semibold, design: .monospaced))
                .frame(maxWidth: .infinity)
                .textSelection(.enabled)
                .accessibilityLabel(tr("Code {0}", prompt.digits.map(String.init).joined(separator: " ")))
            Text(subtitle)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                TimelineView(.periodic(from: .now, by: 1)) { ctx in
                    let left = max(0, Int(prompt.expires.timeIntervalSince(ctx.date).rounded()))
                    Text("\(left)s").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                        .accessibilityLabel(tr("{0} seconds left", left))
                }
                Spacer()
                if prompt.waiting {
                    ProgressView().controlSize(.small)
                    Button(tr("Cancel")) { model.respond(to: prompt, accept: false) }
                } else {
                    Button(prompt.incoming ? tr("Reject") : tr("Cancel")) { model.respond(to: prompt, accept: false) }
                        .keyboardShortcut(compact ? nil : .cancelAction)
                    Button(prompt.incoming ? tr("Accept") : tr("Confirm")) { model.respond(to: prompt, accept: true) }
                        .buttonStyle(.borderedProminent)
                        .tint(Theme.accent)
                        .keyboardShortcut(compact ? nil : .defaultAction)
                }
            }
            .controlSize(compact ? .small : .regular)
        }
        .padding(compact ? Theme.sm + 2 : Theme.md)
        .background {
            if compact {
                RoundedRectangle(cornerRadius: Theme.radius).fill(.quaternary.opacity(0.6))
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var title: String {
        if prompt.waiting { return tr("Waiting for {0} to accept…", prompt.peerName) }
        if prompt.incoming { return tr("{0} ({1}) wants to pair", prompt.peerName, platformName(prompt.peerPlat)) }
        return tr("Pair with {0}?", prompt.peerName)
    }

    private var subtitle: String {
        if prompt.waiting { return tr("Accept the pairing on {0}.", prompt.peerName) }
        if prompt.incoming { return tr("Accept only if {0} shows the same code.", prompt.peerName) }
        return tr("Confirm only if {0} shows the same code.", prompt.peerName)
    }
}

/// Floating, non-activating panels for pairing prompts: they appear above other apps without stealing focus.
@MainActor final class PairPromptPanels {
    static let shared = PairPromptPanels()
    private var panels: [String: NSPanel] = [:]

    func show(_ p: PairPrompt) {
        if let panel = panels[p.id] {
            (panel.contentViewController as? NSHostingController<AnyView>)?.rootView =
                FitWindow.wrap(PairPromptPanelView(prompt: p, model: AppModel.shared), width: 340) { [weak self] in self?.panels[p.id] }
            return
        }
        let host = FitWindow.host(PairPromptPanelView(prompt: p, model: AppModel.shared), width: 340) { [weak self] in self?.panels[p.id] }
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 340, height: 220),
                            styleMask: [.nonactivatingPanel, .titled, .fullSizeContentView, .utilityWindow],
                            backing: .buffered, defer: false)
        panel.contentViewController = host
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isMovableByWindowBackground = true
        panel.level = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue + 1) // above AirBridge's own menu bar panel
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isReleasedWhenClosed = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.standardWindowButton(.closeButton)?.isHidden = true
        panel.standardWindowButton(.miniaturizeButton)?.isHidden = true
        panel.standardWindowButton(.zoomButton)?.isHidden = true
        panel.layoutIfNeeded()
        if let screen = NSScreen.main {
            let v = screen.visibleFrame
            let size = panel.frame.size
            let offset = CGFloat(panels.count) * 24
            panel.setFrameOrigin(NSPoint(x: v.maxX - size.width - 16 - offset, y: v.maxY - size.height - 16 - offset))
        }
        panels[p.id] = panel
        panel.orderFrontRegardless()
        NSAccessibility.post(element: panel, notification: .windowCreated)
    }

    func dismiss(_ id: String) {
        panels.removeValue(forKey: id)?.close()
    }
}

struct PairPromptPanelView: View {
    let prompt: PairPrompt
    @ObservedObject var model: AppModel

    var body: some View {
        PairPromptCard(prompt: prompt, model: model)
            .frame(width: 340)
            .background(.regularMaterial)
    }
}

struct TargetSelectionView: View {
    @ObservedObject var model: AppModel
    /// Empty = normal mode (a click sends). Press and hold (or ⌘-click) a device to pick several.
    @State private var chosen: Set<String> = []

    private var targets: [PeerInfo] { model.readyPeers.filter { $0.caps.contains("xfer") } }
    private var picking: Bool { !chosen.isEmpty }

    var body: some View {
        VStack(spacing: 16) {
            Text(tr("Send to Device")).font(.title3).fontWeight(.bold)
            Text(picking ? tr("{0} selected", chosen.count) : tr("{0} file(s) ready to send", model.pendingShare.count))
                .font(.subheadline).foregroundStyle(.secondary)

            if targets.isEmpty {
                Text(tr("No devices connected.")).foregroundStyle(.secondary)
            }
            List {
                ForEach(targets) { peer in
                    let on = chosen.contains(peer.id)
                    HStack {
                        Image(systemName: platformIcon(peer.platform, id: peer.id))
                        Text(peer.name)
                        Spacer()
                        if picking {
                            Image(systemName: on ? "checkmark.circle.fill" : "circle")
                                .foregroundStyle(on ? Color.primary : Color.secondary)
                        } else {
                            Image(systemName: "paperplane.fill").foregroundStyle(.secondary)
                        }
                    }
                    .padding(8)
                    .contentShape(Rectangle())
                    .onLongPressGesture(minimumDuration: 0.45) { toggle(peer.id) }
                    .highPriorityGesture(TapGesture().modifiers(.command).onEnded { toggle(peer.id) })
                    .onTapGesture { if picking { toggle(peer.id) } else { send([peer.id]) } }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(picking && on ? [.isButton, .isSelected] : .isButton)
                    .accessibilityAction { if picking { toggle(peer.id) } else { send([peer.id]) } }
                    .accessibilityAction(named: tr("Choose several")) { toggle(peer.id) }
                }
                airWebRow
            }
            .frame(height: targets.isEmpty ? 68 : 200)
            .cornerRadius(8)

            HStack {
                if !picking, targets.count > 1 {
                    Text(tr("Hold or ⌘-click to choose several")).font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Button(tr("Cancel")) {
                    model.cancelPendingShare()
                    AppDelegate.shared?.closeTargetSelection()
                }
                .keyboardShortcut(.cancelAction)
                if picking {
                    Button(chosen.count > 1 ? tr("Send to {0}", chosen.count) : tr("Send")) { send(Array(chosen)) }
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding()
        .frame(width: 350)
        .onChange(of: targets.map(\.id)) { chosen.formIntersection(targets.map(\.id)) }
    }

    /// Offers the files on a web page for a device without the app (QR code + link).
    private var airWebRow: some View {
        HStack {
            Image(systemName: "qrcode.viewfinder")
            VStack(alignment: .leading, spacing: 1) {
                Text("AirWeb")
                Text(tr("Send to a phone or computer without the app"))
                    .font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            Image(systemName: "chevron.right").foregroundStyle(.secondary)
        }
        .padding(8)
        .contentShape(Rectangle())
        .onTapGesture { openAirWeb() }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { openAirWeb() }
    }

    private func openAirWeb() {
        chosen = []
        let (files, batches) = model.takePendingShare()
        AppDelegate.shared?.closeTargetSelection()
        AirWebWindow.shared.show(offering: files, batches: batches)
    }

    private func toggle(_ id: String) {
        if chosen.contains(id) { chosen.remove(id) } else { chosen.insert(id) }
    }

    private func send(_ ids: [String]) {
        let live = targets.map(\.id).filter(ids.contains)
        guard !live.isEmpty else { return }
        model.sendPendingShare(to: live)
        chosen = []
        AppDelegate.shared?.closeTargetSelection()
    }
}

struct ClipboardFiltersView: View {
    @AppStorage("ClipboardFilters") private var filtersData: Data = Data()
    @State private var filters: [ClipboardFilter] = []
    @State private var newKeyword: String = ""
    @State private var selectedType: FilterType = .startsWith

    var body: some View {
        VStack(spacing: 16) {
            Text(tr("Copied text matching these rules is never sent to other devices."))
                .font(.headline)

            List {
                ForEach(filters) { filter in
                    HStack {
                        Text(tr(filter.type.rawValue))
                            .fontWeight(.semibold)
                            .frame(width: 100, alignment: .leading)
                        Text("\"\(filter.keyword)\"")
                        Spacer()
                        Button(tr("Delete")) {
                            filters.removeAll { $0.id == filter.id }
                            saveFilters()
                        }
                    }
                }
            }
            .border(Color.gray.opacity(0.2))

            HStack {
                Picker("", selection: $selectedType) {
                    ForEach(FilterType.allCases, id: \.self) { type in
                        Text(tr(type.rawValue)).tag(type)
                    }
                }
                .frame(width: 120)

                TextField(tr("Keyword"), text: $newKeyword)
                    .textFieldStyle(RoundedBorderTextFieldStyle())

                Button(tr("Add")) {
                    guard !newKeyword.isEmpty else { return }
                    filters.append(ClipboardFilter(type: selectedType, keyword: newKeyword))
                    newKeyword = ""
                    saveFilters()
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding()
        .onAppear {
            if let decoded = try? JSONDecoder().decode([ClipboardFilter].self, from: filtersData) {
                self.filters = decoded
            }
        }
    }

    private func saveFilters() {
        if let encoded = try? JSONEncoder().encode(filters) {
            filtersData = encoded
        }
    }
}


/// AirWeb keeps running when its window is closed: say so on the main menu, and let it be stopped from there too.
struct AirWebRunningRow: View {
    @ObservedObject var session: AirWebSession

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "qrcode.viewfinder").font(.system(size: 14)).foregroundStyle(.secondary).frame(width: 26)
            VStack(alignment: .leading, spacing: 1) {
                Text(tr("AirWeb is running")).font(.callout)
                Text(session.peers.isEmpty ? tr("No one connected yet") : tr("{0} connected", session.peers.count))
                    .font(.caption2).foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            Button(tr("Open")) { AirWebWindow.shared.show() }.controlSize(.small)
            Button(tr("Stop")) { AirWebWindow.shared.stop() }.controlSize(.small)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: Theme.radius).fill(Color.primary.opacity(0.05)))
        .accessibilityElement(children: .contain)
    }
}
