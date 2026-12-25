import UIKit
import CryptoKit
import UniformTypeIdentifiers

/// Clipboard sync (§5, §5.1) as far as iOS allows it.
///
/// iOS lets an app read the clipboard only while it is on screen, and asks "Allow Paste?" unless the user set
/// Settings › AirBridge › Paste from Other Apps › Allow (or the read comes from a system Paste button). There is no copy
/// event for apps in the background. So:
/// - Incoming clipboards are put on the iPhone's clipboard right away (writing never asks).
/// - What you copied elsewhere is sent when AirBridge opens (setting, on by default), or when you tap Send clipboard.
@MainActor final class ClipboardSync {
    static let shared = ClipboardSync()

    /// Kept across launches: iOS often closes AirBridge in the background, and a copy made while it was closed must still
    /// count as new when it opens again. (The count restarts after a reboot; the hashes stop the same text going twice.)
    private var lastChangeCount: Int {
        get { UserDefaults.standard.object(forKey: "ClipboardSeenCount") as? Int ?? -1 }
        set { UserDefaults.standard.set(newValue, forKey: "ClipboardSeenCount") }
    }
    private var lastReceivedHash: Data? {
        get { UserDefaults.standard.data(forKey: "ClipboardReceivedHash") }
        set { UserDefaults.standard.set(newValue, forKey: "ClipboardReceivedHash") }
    }
    private var lastSentHash: Data? {
        get { UserDefaults.standard.data(forKey: "ClipboardSentHash") }
        set { UserDefaults.standard.set(newValue, forKey: "ClipboardSentHash") }
    }
    /// The clipboard changed while no device that takes it was connected: send once one is.
    private var waitingForPeer = false

    static let autoSendKey = "ClipboardSendOnOpen"
    static var sendOnOpen: Bool {
        get { UserDefaults.standard.object(forKey: autoSendKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: autoSendKey) }
    }

    func start() {
        NotificationCenter.default.addObserver(forName: UIPasteboard.changedNotification, object: nil, queue: .main) { _ in
            // Something in this app copied (a text field, a share sheet). Treat it like a copy anywhere else.
            MainActor.assumeIsolated { ClipboardSync.shared.appBecameActive() }
        }
    }

    /// AirBridge is on screen: if the clipboard changed since we last looked, send it.
    func appBecameActive() {
        applyLate()
        let pb = UIPasteboard.general
        guard pb.changeCount != lastChangeCount else { return }
        guard ClipboardSync.sendOnOpen else { lastChangeCount = pb.changeCount; return }
        // (No applicationState check: when the scene turns active the app still reports .inactive for a moment.)
        guard UIApplication.shared.applicationState != .background else { return }
        guard PeerManager.shared.peers().contains(where: { $0.caps.contains("clip") && !PeerStore.shared.isClipboardOff($0.id) }) else { waitingForPeer = true; return }
        lastChangeCount = pb.changeCount
        sendCurrent(manual: false)
    }

    /// Asked for by name (a widget, the Lock Screen card, Control Center): sent to one device or all, as soon as it is
    /// connected. AirBridge may have been started for this very tap.
    private var wanted: (to: String?, until: Date)?

    func requestSend(to id: String?) {
        wanted = (id, Date().addingTimeInterval(10))
        serveWanted(PeerManager.shared.peers())
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self] in
            guard let self, self.wanted != nil else { return }
            self.wanted = nil
            let name = id.flatMap { i in AppModel.shared.devices.first { $0.id == i }?.name }
            AppModel.shared.notice(name.map { tr("{0} isn't connected", $0) } ?? tr("No device is connected"))
        }
    }

    private func serveWanted(_ peers: [PeerInfo]) {
        guard let w = wanted, w.until > Date(), UIApplication.shared.applicationState != .background,
              peers.contains(where: { $0.caps.contains("clip") && !PeerStore.shared.isClipboardOff($0.id) && (w.to == nil || w.to == $0.id) }) else { return }
        wanted = nil
        waitingForPeer = false
        sendCurrent(manual: true, to: w.to)
    }

    /// A device connected: a copy made while nothing was connected goes out now.
    func peersChanged(_ peers: [PeerInfo]) {
        serveWanted(peers)
        guard waitingForPeer, peers.contains(where: { $0.caps.contains("clip") && !PeerStore.shared.isClipboardOff($0.id) }) else { return }
        waitingForPeer = false
        appBecameActive()
    }

    /// Reads the clipboard (iOS may ask "Allow Paste?") and sends it to every connected device.
    func sendCurrent(manual: Bool, to only: String? = nil) {
        let pb = UIPasteboard.general
        lastChangeCount = pb.changeCount
        if pb.hasStrings, let text = pb.string, !text.isEmpty {
            send(text: text, manual: manual, to: only)
        } else if pb.hasURLs, let url = pb.url {
            send(text: url.absoluteString, manual: manual, to: only)
        } else if pb.hasImages {
            if let data = pb.data(forPasteboardType: UTType.png.identifier) ?? pb.image?.pngData() {
                send(image: data, name: "clipboard.png", manual: manual, to: only)
            }
        } else if manual {
            AppModel.shared.notice(tr("The clipboard is empty"))
        }
    }

    /// Sends what the system Paste button handed over (no "Allow Paste?" prompt).
    func send(pasted text: String?, image: Data?) {
        lastChangeCount = UIPasteboard.general.changeCount
        if let text, !text.isEmpty { send(text: text, manual: true) }
        else if let image { send(image: image, name: "clipboard.png", manual: true) }
    }

    func send(text: String, manual: Bool, to only: String? = nil) {
        let h = ClipboardSync.hash(Data(text.utf8))
        if !manual && (h == lastReceivedHash || h == lastSentHash) { return }
        guard text.utf8.count <= Proto.clipMaxBytes else {
            AppModel.shared.notice(tr("Clipboard too large to sync (over 512 KB)"))
            return
        }
        let targets = PeerManager.shared.peers().filter { $0.caps.contains("clip") && !PeerStore.shared.isClipboardOff($0.id) && (only == nil || only == $0.id) }
        guard !targets.isEmpty else {
            if manual {
                if let only, PeerStore.shared.isClipboardOff(only) {
                    AppModel.shared.notice(tr("Clipboard sync is off for this device"))
                } else {
                    AppModel.shared.notice(tr("No device is connected"))
                }
            }
            return
        }
        lastSentHash = h
        // This copy is the latest now: what came from another device, copied again later, goes out too (#65).
        if h != lastReceivedHash { lastReceivedHash = nil }
        PeerManager.shared.broadcastClip(["t": "clip", "kind": "text", "text": text, "ts": Proto.nowMs()], only: only)
        if manual { AppModel.shared.notice(ClipboardSync.sentText(targets)) }
    }

    private func send(image data: Data, name: String, manual: Bool, to only: String? = nil) {
        let h = ClipboardSync.hash(data)
        if !manual && (h == lastReceivedHash || h == lastSentHash) { return }
        guard data.count <= Proto.clipImageMaxBytes else {
            AppModel.shared.notice(tr("That image is too big to sync (over 25 MB)"))
            return
        }
        let targets = PeerManager.shared.peers().filter { $0.caps.contains("clip_media") && !PeerStore.shared.isClipboardOff($0.id) && (only == nil || only == $0.id) }
        guard !targets.isEmpty else {
            if manual {
                if let only, PeerStore.shared.isClipboardOff(only) {
                    AppModel.shared.notice(tr("Clipboard sync is off for this device"))
                } else {
                    AppModel.shared.notice(tr("No connected device takes pictures from the clipboard"))
                }
            }
            return
        }
        guard let file = ClipboardInbox.outFile(named: name, data: data) else { return }
        lastSentHash = h
        if h != lastReceivedHash { lastReceivedHash = nil }
        PeerManager.shared.broadcastClipMedia([file], only: only) { ClipboardInbox.discard(file) }
        if manual { AppModel.shared.notice(ClipboardSync.sentText(targets)) }
    }

    private static func sentText(_ targets: [PeerInfo]) -> String {
        targets.count == 1 ? tr("Clipboard sent to {0}", targets[0].name) : tr("Clipboard sent to {0} devices", targets.count)
    }

    // MARK: Receiving

    /// Called on the network queue for an incoming `clip`.
    nonisolated static func receive(_ msg: [String: Any], from peerId: String) {
        guard !PeerStore.shared.isClipboardOff(peerId) else { return }
        guard msg.str("kind") == "text", let text = msg.str("text"), !text.isEmpty,
              text.utf8.count <= Proto.clipMaxBytes else { return }
        onMain { ClipboardSync.shared.apply(text, from: peerId); Surfaces.received(text, from: peerId) }
    }

    private func apply(_ text: String, from peerId: String) {
        lastReceivedHash = ClipboardSync.hash(Data(text.utf8))
        lastSentHash = nil
        let pb = UIPasteboard.general
        pb.string = text
        lastChangeCount = pb.changeCount
        if UIApplication.shared.applicationState == .background {
            // iOS may not let an app in the background change the clipboard: keep it for the next time AirBridge opens.
            Self.dropLateFiles() // the newer copy counts
            UserDefaults.standard.set(text, forKey: Self.lateKey)
            let name = AppModel.shared.devices.first { $0.id == peerId }?.name ?? tr("another device")
            LocalAlerts.post(id: "clip", title: tr("Copied on {0}", name), body: String(text.prefix(200)), thread: "clip", sound: false)
        }
    }

    private static let lateKey = "ClipboardArrivedLate"

    /// A copy that arrived while AirBridge was closed goes on the clipboard now, unless something newer was copied since.
    private func applyLate() {
        if let names = UserDefaults.standard.stringArray(forKey: Self.lateFilesKey) {
            UserDefaults.standard.removeObject(forKey: Self.lateFilesKey)
            LocalAlerts.remove(id: "clip")
            let urls = names.map { Self.lateFolder.appendingPathComponent($0) }
            if UIPasteboard.general.changeCount == lastChangeCount { put(urls) }
            try? FileManager.default.removeItem(at: Self.lateFolder)
            return
        }
        guard let text = UserDefaults.standard.string(forKey: Self.lateKey) else { return }
        UserDefaults.standard.removeObject(forKey: Self.lateKey)
        LocalAlerts.remove(id: "clip")
        let pb = UIPasteboard.general
        guard pb.changeCount == lastChangeCount else { return }
        pb.string = text
        lastChangeCount = pb.changeCount
    }

    /// A clipboard transfer (§5.1) arrived: one image becomes a picture on the clipboard, anything else a list of files.
    func applyFiles(_ urls: [URL]) {
        put(urls)
        guard UIApplication.shared.applicationState == .background else {
            for u in urls { try? FileManager.default.removeItem(at: u) }
            return
        }
        // Like text: iOS may not let an app in the background change the clipboard, so it is kept for the next time AirBridge opens.
        Self.dropLateFiles()
        UserDefaults.standard.removeObject(forKey: Self.lateKey)
        try? FileManager.default.createDirectory(at: Self.lateFolder, withIntermediateDirectories: true)
        let kept = urls.filter { (try? FileManager.default.moveItem(at: $0, to: Self.lateFolder.appendingPathComponent($0.lastPathComponent))) != nil }
        guard !kept.isEmpty else { return }
        UserDefaults.standard.set(kept.map(\.lastPathComponent), forKey: Self.lateFilesKey)
        let picture = kept.count == 1 && UTType(filenameExtension: kept[0].pathExtension)?.conforms(to: .image) == true
        LocalAlerts.post(id: "clip", title: picture ? tr("Picture copied on another device") : tr("Files copied on another device"),
                         body: tr("Open AirBridge, then paste it anywhere."), thread: "clip", sound: false)
    }

    private static let lateFilesKey = "ClipboardFilesArrivedLate"
    private static var lateFolder: URL { ClipboardInbox.root.appendingPathComponent("late", isDirectory: true) }

    private static func dropLateFiles() {
        UserDefaults.standard.removeObject(forKey: lateFilesKey)
        try? FileManager.default.removeItem(at: lateFolder)
    }

    /// One picture becomes a picture on the clipboard, anything else a list of files.
    private func put(_ urls: [URL]) {
        var items: [[String: Any]] = []
        var hashInput = Data()
        for url in urls {
            guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else { continue }
            let type = UTType(filenameExtension: url.pathExtension) ?? .data
            items.append([type.identifier: data])
            hashInput.append(data)
        }
        guard !items.isEmpty else { return }
        lastReceivedHash = ClipboardSync.hash(hashInput)
        lastSentHash = nil
        let pb = UIPasteboard.general
        pb.setItems(items)
        lastChangeCount = pb.changeCount
    }

    private static func hash(_ d: Data) -> Data { Data(SHA256.hash(data: d)) }
}

/// Where clipboard transfers (§5.1) live: a private cache folder, never the Files app folder.
nonisolated enum ClipboardInbox {
    static var root: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Clipboard", isDirectory: true)
    }
    static var directory: URL { root.appendingPathComponent("in", isDirectory: true) }
    static var outbox: URL { root.appendingPathComponent("out", isDirectory: true) }

    static func outFile(named name: String, data: Data) -> URL? {
        let dir = outbox.appendingPathComponent(UUID().uuidString, isDirectory: true)
        guard (try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)) != nil else { return nil }
        let url = dir.appendingPathComponent(name)
        return (try? data.write(to: url)) == nil ? nil : url
    }

    static func discard(_ url: URL) { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }

    static func purgeOld(age: TimeInterval = 86_400) {
        let fm = FileManager.default
        let cutoff = Date().addingTimeInterval(-age)
        for sub in [directory, outbox] {
            for item in (try? fm.contentsOfDirectory(at: sub, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [] {
                let when = (try? item.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantFuture
                if when < cutoff { try? fm.removeItem(at: item) }
            }
        }
    }
}
