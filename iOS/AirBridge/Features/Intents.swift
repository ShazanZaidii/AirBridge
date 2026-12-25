import AppIntents
import UIKit
import UniformTypeIdentifiers

/// "Send Clipboard": the action behind Back Tap, the Action Button, Control Center and Siri. It runs without opening
/// AirBridge. The bundled "Send Clipboard" shortcut reads the clipboard first (Shortcuts may read it at any time, an app
/// in the background may not) and hands it in as `content`; run on its own, the action reads the clipboard itself.
struct SendClipboardIntent: AppIntent {
    static let title: LocalizedStringResource = "Send Clipboard"
    static let description = IntentDescription("Sends what you copied to the computers and phones AirBridge is connected to.")
    static let openAppWhenRun = false

    @Parameter(title: "Content", supportedContentTypes: [.item])
    var content: IntentFile?

    static var parameterSummary: some ParameterSummary {
        Summary("Send \(\.$content) with AirBridge")
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (text, ok) = await IntentSend.clipboard(content)
        await AppModel.shared.noteSendRun(viaShortcut: content != nil, result: text, ok: ok)
        return .result(dialog: IntentDialog(stringLiteral: text))
    }
}

struct AirBridgeShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: SendClipboardIntent(),
                    phrases: ["Send clipboard with \(.applicationName)", "Send my clipboard with \(.applicationName)"],
                    shortTitle: "Send Clipboard",
                    systemImageName: "doc.on.clipboard")
    }
}

@MainActor enum IntentSend {
    /// Connects (iOS may have just started AirBridge for this), sends, and says where it went.
    static func clipboard(_ file: IntentFile?) async -> (String, Bool) {
        await send(file)
    }

    private static func send(_ file: IntentFile?) async -> (String, Bool) {
        Start.network()
        PeerManager.shared.appBecameActive()
        guard let peers = await connectedPeers(cap: "clip") else {
            return (tr("No device is connected. Check that your computer is on and on the same Wi-Fi."), false)
        }
        let names = peers.count == 1 ? peers[0].name : tr("{0} devices", peers.count)

        if let file {
            let type = file.type ?? UTType(filenameExtension: (file.filename as NSString).pathExtension)
            if type?.conforms(to: .image) == true {
                return await sendImage(file.data, names: names) ? (tr("Picture sent to {0}", names), true) : (tr("Couldn't send that picture"), false)
            }
            guard let text = String(data: file.data, encoding: .utf8), !text.isEmpty else { return (tr("There was nothing to send"), false) }
            return await sendText(text, names: names)
        }

        // No content handed in: read the clipboard here. iOS may refuse that to an app in the background.
        let pb = UIPasteboard.general
        if pb.hasStrings, let text = pb.string, !text.isEmpty { return await sendText(text, names: names) }
        if pb.hasURLs, let url = pb.url { return await sendText(url.absoluteString, names: names) }
        if pb.hasImages, let png = pb.image?.pngData() {
            return await sendImage(png, names: names) ? (tr("Picture sent to {0}", names), true) : (tr("Couldn't send that picture"), false)
        }
        return (tr("Couldn't read the clipboard. Use the Send Clipboard shortcut from AirBridge's settings."), false)
    }

    private static func sendText(_ text: String, names: String) async -> (String, Bool) {
        ClipboardSync.shared.send(text: text, manual: true)
        // The message only has to leave the iPhone before iOS suspends AirBridge again.
        try? await Task.sleep(for: .milliseconds(600))
        return (tr("Clipboard sent to {0}", names), true)
    }

    private static func sendImage(_ data: Data, names: String) async -> Bool {
        guard data.count <= Proto.clipImageMaxBytes, let file = ClipboardInbox.outFile(named: "clipboard.png", data: data) else { return false }
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            let once = Once { done.resume() }
            PeerManager.shared.broadcastClipMedia([file]) { ClipboardInbox.discard(file); once.run() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 25) { once.run() }
        }
        return true
    }

    /// The connected devices that take `cap`, once the first is ready (a moment more for the rest); nil after 8 s.
    private static func connectedPeers(cap: String) async -> [PeerInfo]? {
        let start = Date()
        var firstSeen: Date?
        while Date().timeIntervalSince(start) < 8 {
            let peers = PeerManager.shared.peers().filter { $0.caps.contains(cap) && !PeerStore.shared.isClipboardOff($0.id) }
            if !peers.isEmpty {
                if firstSeen == nil { firstSeen = Date() }
                let expected = PeerStore.shared.all().filter { !$0.clipboardOff }.count
                if peers.count >= expected || Date().timeIntervalSince(firstSeen!) > 1.2 { return peers }
            }
            try? await Task.sleep(for: .milliseconds(100))
        }
        let peers = PeerManager.shared.peers().filter { $0.caps.contains(cap) && !PeerStore.shared.isClipboardOff($0.id) }
        return peers.isEmpty ? nil : peers
    }
}

/// Runs its block the first time `run()` is called, from any thread.
nonisolated final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var block: (() -> Void)?
    init(_ block: @escaping () -> Void) { self.block = block }
    func run() {
        lock.lock(); let b = block; block = nil; lock.unlock()
        b?()
    }
}
