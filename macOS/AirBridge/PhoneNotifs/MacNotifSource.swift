import AppKit
import SQLite3

/// This Mac's own notifications on your other devices (docs/protocol.md §13 as a source, like a phone and the Windows and
/// Linux apps). macOS has no API for another app's notifications, but Notification Center keeps the ones it still holds
/// in its own store (~/Library/Group Containers/group.com.apple.usernoted/db2/db, a SQLite file behind Full Disk Access,
/// the same grant Screen Time's history uses). While a device that shows notifications is connected, AirBridge reads a
/// private copy of it every few seconds (never the live file, which usernoted writes through its log) and sends what
/// changed: a new one pops up there, one cleared here goes there too. They can be opened from there (the app comes
/// forward here); macOS lets no app clear or answer another app's notification, so those say so. AirBridge's own
/// banners (the phone's notifications) are left out.
nonisolated final class MacNotifSource: @unchecked Sendable {
    static let shared = MacNotifSource()
    static let cap = "notif_source"
    /// Settings › Phone: "This Mac's notifications" (default on).
    static let shareKey = "ShareThisMacsNotifications"
    static var shareEnabled: Bool { UserDefaults.standard.object(forKey: shareKey) as? Bool ?? true }

    static var storeURL: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Group Containers/group.com.apple.usernoted/db2/db")
    }

    /// The store can be read: Full Disk Access is on (a read is what macOS refuses without it).
    static var readable: Bool {
        guard let h = try? FileHandle(forReadingFrom: storeURL) else { return false }
        defer { try? h.close() }
        return (try? h.read(upToCount: 16))?.count == 16
    }

    struct Item: Equatable {
        let key: String
        let pkg: String
        let title: String
        let text: String
        let ts: Int64
    }

    private let queue = DispatchQueue(label: "com.shazan.airbridge.mac-notifs")
    private var current: [String: Item] = [:]
    private var order: [String] = []
    private var read = false
    private var stamp: Date?
    private var sinks: Set<String> = []
    private var unsubscribed: Set<String> = []
    private var iconsSent: [String: Set<String>] = [:]
    private var timer: DispatchSourceTimer?
    private var names: [String: String] = [:]

    // MARK: Peers and commands (any thread)

    func peersChanged(_ peers: [PeerInfo]) {
        queue.async { [self] in
            let now = Set(peers.filter { $0.caps.contains("notif_sink") }.map(\.id))
            let fresh = now.subtracting(sinks)
            sinks = now
            unsubscribed.formIntersection(now)
            iconsSent = iconsSent.filter { now.contains($0.key) }
            guard Self.shareEnabled, !now.isEmpty, Self.readable else { stop(); return }
            if !read { poll(force: true) }
            for p in fresh { resync(p) }
            start()
        }
    }

    /// Settings switch changed.
    func settingsChanged() {
        queue.async { [self] in
            if Self.shareEnabled {
                guard Self.readable else { return }
                poll(force: true)
                iconsSent = [:]
                for p in sinks { resync(p) }
                start()
            } else {
                stop()
                for p in sinks {
                    send(p, ["t": "notif_state", "notifs": false, "calls": false, "why": "off"])
                    send(p, ["t": "notif_reset"])
                }
            }
        }
    }

    /// Commands from a device showing this Mac's notifications. True when it was one.
    static func isCommand(_ t: String) -> Bool {
        ["notif_sub", "notif_dismiss", "notif_open", "notif_reply", "notif_action"].contains(t)
    }

    func command(from peer: String, _ msg: [String: Any]) {
        let t = msg["t"] as? String ?? ""
        let key = msg["key"] as? String ?? ""
        queue.async { [self] in
            switch t {
            case "notif_sub":
                if msg["notifs"] as? Bool == false { unsubscribed.insert(peer) } else { unsubscribed.remove(peer) }
            case "notif_open":
                guard let item = current[key], let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: item.pkg) else {
                    send(peer, Self.result(key, "open", false, "gone")); return
                }
                DispatchQueue.main.async {
                    NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { app, _ in
                        self.queue.async { self.send(peer, Self.result(key, "open", app != nil, "failed")) }
                    }
                }
            case "notif_dismiss":
                // A notification Notification Center is drawing (banner, alert, open list) is closed like a click on
                // its X. One already tucked away in the list can't be reached; the device just stops showing it.
                guard let item = current[key] else { send(peer, Self.result(key, "dismiss", false, "gone")); return }
                Self.axQueue.async {
                    let ok = NotificationCenterAX.dismiss(title: item.title, body: Self.bodyLine(item.text))
                    self.queue.async {
                        if ok { self.forget(key) }
                        self.send(peer, Self.result(key, "dismiss", ok, "not_shown"))
                    }
                }
            case "notif_reply":
                // Reply the way a person does: the banner's Reply, the text, Send (Messages, WhatsApp, Slack…).
                guard let item = current[key] else { send(peer, Self.result(key, "reply", false, "gone")); return }
                let text = String((msg["text"] as? String ?? "").prefix(4000))
                guard !text.isEmpty else { send(peer, Self.result(key, "reply", false, "failed")); return }
                Self.axQueue.async {
                    let ok = NotificationCenterAX.reply(title: item.title, body: Self.bodyLine(item.text), text: text)
                    self.queue.async { self.send(peer, Self.result(key, "reply", ok, "not_shown")) }
                }
            case "notif_action":
                send(peer, Self.result(key, "action", false, "no_action"))
            default: break
            }
        }
    }

    /// Pressing buttons in Notification Center waits for it to redraw: never on the main thread or the reading queue.
    static let axQueue = DispatchQueue(label: "com.shazan.airbridge.mac-notifs.ax")

    static func bodyLine(_ s: String) -> String { String(s.split(separator: "\n").last ?? "") }

    /// Apps whose banners offer Reply; the device shows a reply box for these.
    static let replyApps: Set<String> = ["com.apple.MobileSMS", "net.whatsapp.WhatsApp", "desktop.WhatsApp", "ru.keepcoder.Telegram",
                                         "com.tinyspeck.slackmacgap", "com.hnc.Discord", "org.whispersystems.signal-desktop"]

    /// Closed from another device: stop listing it there (queue).
    private func forget(_ key: String) {
        guard current.removeValue(forKey: key) != nil else { return }
        order.removeAll { $0 == key }
        for p in sinks where !unsubscribed.contains(p) { send(p, ["t": "notif_remove", "key": key]) }
    }

    // MARK: Reading (queue)

    private func start() {
        guard timer == nil else { return }
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 3, repeating: 3, leeway: .milliseconds(500))
        t.setEventHandler { [weak self] in self?.poll(force: false) }
        t.resume()
        timer = t
    }

    private func stop() {
        timer?.cancel()
        timer = nil
    }

    /// Reads the store when it changed and sends the differences.
    private func poll(force: Bool) {
        let fm = FileManager.default
        let dates = ["", "-wal"].compactMap { (try? fm.attributesOfItem(atPath: Self.storeURL.path + $0))?[.modificationDate] as? Date }
        let newest = dates.max()
        if !force, newest == stamp { return }
        stamp = newest
        guard let items = Self.readStore() else { return }
        let mine = Bundle.main.bundleIdentifier ?? "com.shazan.airbridge"
        let list = items.filter { !$0.pkg.hasPrefix(mine) }
        let first = !read
        read = true
        let now = Dictionary(list.map { ($0.key, $0) }, uniquingKeysWith: { a, _ in a })
        let removed = current.keys.filter { now[$0] == nil }
        var changed: [(Item, Bool)] = []
        for item in list where current[item.key] != item {
            changed.append((item, current[item.key] == nil && !first))
        }
        current = now
        let newOrder = list.map(\.key)
        let orderChanged = newOrder != order
        order = newOrder
        guard Self.shareEnabled else { return }
        for p in sinks where !unsubscribed.contains(p) {
            for k in removed { send(p, ["t": "notif_remove", "key": k]) }
            for (item, alert) in changed {
                sendIcon(p, item.pkg)
                send(p, post(item, alert: alert))
            }
            if orderChanged || !changed.isEmpty || !removed.isEmpty { send(p, ["t": "notif_order", "keys": order, "silent": [String]()]) }
        }
    }

    private func resync(_ p: String) {
        send(p, ["t": "notif_state", "notifs": true, "calls": false])
        send(p, ["t": "notif_reset"])
        for k in order.reversed() {
            guard let item = current[k] else { continue }
            sendIcon(p, item.pkg)
            send(p, post(item, alert: false))
        }
        send(p, ["t": "notif_order", "keys": order, "silent": [String]()])
    }

    private func post(_ i: Item, alert: Bool) -> [String: Any] {
        ["t": "notif_post", "key": i.key, "pkg": i.pkg, "app": appName(i.pkg), "title": String(i.title.prefix(200)),
         "text": String(i.text.prefix(2000)), "ts": i.ts, "cat": "other", "reply": Self.replyApps.contains(i.pkg), "alert": alert]
    }

    private func appName(_ bundle: String) -> String {
        if let n = names[bundle] { return n }
        var name = bundle.split(separator: ".").last.map(String.init) ?? bundle
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) {
            name = FileManager.default.displayName(atPath: url.path)
            if name.hasSuffix(".app") { name = String(name.dropLast(4)) }
        }
        names[bundle] = name
        return name
    }

    private func sendIcon(_ peer: String, _ pkg: String) {
        var have = iconsSent[peer] ?? []
        guard !have.contains(pkg) else { return }
        have.insert(pkg)
        iconsSent[peer] = have
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: pkg),
              let png = Self.iconPNG(NSWorkspace.shared.icon(forFile: url.path)) else { return }
        send(peer, ["t": "notif_icon", "pkg": pkg, "png": png.base64EncodedString()])
    }

    static func iconPNG(_ image: NSImage) -> Data? {
        let size = 64
        guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4,
                                         hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        image.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
        NSGraphicsContext.restoreGraphicsState()
        return rep.representation(using: .png, properties: [:])
    }

    private func send(_ peer: String, _ msg: [String: Any]) { _ = PeerManager.shared.send(to: peer, msg) }

    static func result(_ key: String, _ op: String, _ ok: Bool, _ reason: String) -> [String: Any] {
        var m: [String: Any] = ["t": "notif_result", "key": key, "op": op, "ok": ok]
        if !ok { m["reason"] = reason }
        return m
    }

    // MARK: The store

    /// What Notification Center holds now, newest first; nil when it can't be read.
    static func readStore() -> [Item]? {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory.appendingPathComponent("airbridge-notifs-\(UUID().uuidString)")
        guard (try? fm.createDirectory(at: dir, withIntermediateDirectories: true)) != nil else { return nil }
        defer { try? fm.removeItem(at: dir) }
        let copy = dir.appendingPathComponent("db")
        do { try fm.copyItem(at: storeURL, to: copy) } catch { return nil }
        for ext in ["-wal", "-shm"] {
            let src = URL(fileURLWithPath: storeURL.path + ext)
            if fm.fileExists(atPath: src.path) { try? fm.copyItem(at: src, to: URL(fileURLWithPath: copy.path + ext)) }
        }
        var db: OpaquePointer?
        guard sqlite3_open_v2(copy.path, &db, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK else { sqlite3_close(db); return nil }
        defer { sqlite3_close(db) }
        var stmt: OpaquePointer?
        let sql = "SELECT data, delivered_date FROM record ORDER BY delivered_date DESC LIMIT 100"
        guard sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK else { return nil }
        defer { sqlite3_finalize(stmt) }
        var out: [Item] = []
        while sqlite3_step(stmt) == SQLITE_ROW {
            guard let blob = sqlite3_column_blob(stmt, 0) else { continue }
            let data = Data(bytes: blob, count: Int(sqlite3_column_bytes(stmt, 0)))
            let delivered: Double? = sqlite3_column_type(stmt, 1) == SQLITE_NULL ? nil : sqlite3_column_double(stmt, 1)
            if let item = decode(data, delivered: delivered) { out.append(item) }
        }
        return out
    }

    /// One record's binary plist: {app, date, uuid, req: {titl, subt, body, …}}.
    static func decode(_ data: Data, delivered: Double?) -> Item? {
        guard let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let app = plist["app"] as? String, !app.isEmpty else { return nil }
        let req = plist["req"] as? [String: Any] ?? [:]
        let text = { (k: String) -> String in (req[k] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "" }
        let (title, subtitle, body) = (text("titl"), text("subt"), text("body"))
        guard !(title.isEmpty && body.isEmpty) else { return nil }
        let key: String
        if let u = plist["uuid"] as? Data, u.count == 16 {
            key = u.withUnsafeBytes { NSUUID(uuidBytes: $0.bindMemory(to: UInt8.self).baseAddress!).uuidString }
        } else if let iden = req["iden"] as? String {
            key = "\(app)/\(iden)"
        } else { return nil }
        let seconds = delivered ?? (plist["date"] as? Double) ?? 0
        let ts = Int64((Date(timeIntervalSinceReferenceDate: seconds).timeIntervalSince1970 * 1000).rounded())
        let joined = [subtitle, body].filter { !$0.isEmpty }.joined(separator: "\n")
        return Item(key: key, pkg: app, title: title.isEmpty ? subtitle : title, text: title.isEmpty ? body : joined, ts: ts)
    }
}
