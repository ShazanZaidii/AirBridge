import AppKit
import Combine
import CryptoKit
import SwiftUI
import UserNotifications

/// New versions without leaving the app: looks shortly after the start and once a day, says so in a small card, and on "Update"
/// downloads, checks, puts the new app in place of this one and opens it. One request to GitHub, nothing about this Mac
/// in it, and a switch in Settings.
@MainActor
final class Updater: ObservableObject {
    static let shared = Updater()
    enum State: Equatable { case none, ready, loading(Double), installing, failed(String) }
    @Published private(set) var state = State.none
    private(set) var release: UpdateRelease?
    nonisolated static let checkKey = "AirBridge.updateCheck"
    private nonisolated static let home = "https://raw.githubusercontent.com/ShazanZaidii/AirBridge/updates/"
    private var job: Task<Void, Never>?
    private var daily: Timer?

    /// For automatic background checks: another place to look (nil in DEBUG so Xcode builds don't auto-prompt/overwrite).
    private var from: String? {
        if let u = UserDefaults.standard.string(forKey: "AirBridge.updateURL"), !u.isEmpty { return u }
        #if DEBUG
        return nil // a build from Xcode carries another signature: macOS would take its permissions away
        #else
        return Self.home
        #endif
    }
    /// For manual "Check for updates": always has a feed to check (even in DEBUG builds).
    private var checkFrom: String { from ?? Self.home }
    private var mine: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0" }
    var currentVersion: String { mine }
    private var on: Bool { UserDefaults.standard.object(forKey: Self.checkKey) == nil || UserDefaults.standard.bool(forKey: Self.checkKey) }

    func start() {
        guard from != nil else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 8) { Updater.shared.look() }
        daily = Timer.scheduledTimer(withTimeInterval: 24 * 3600, repeats: true) { _ in MainActor.assumeIsolated { Updater.shared.look() } }
    }

    /// The newer version in the signed list, `.some(nil)` when this one is the newest, nil when the list can't be read or isn't ours.
    private func find(_ from: String) async -> UpdateRelease?? {
        guard let list = URL(string: from + "updates.json"), let sig = URL(string: from + "updates.json.sig"),
              let l = await Self.read(list), let s = await Self.read(sig) else { return nil }
        guard UpdateList.genuine(l, signature: String(decoding: s, as: UTF8.self)) else { NSLog("[AirBridge] update: the list of versions is not signed by AirBridge, ignored"); return nil }
        return .some(UpdateList.newer(l, file: "macos", than: mine))
    }

    /// Quiet when there is nothing new or no internet.
    func look() {
        guard on, state == .none, let from else { return }
        Task {
            guard case .some(.some(let r)) = await find(from), state == .none else { return }
            release = r
            state = .ready
            let c = UNMutableNotificationContent()
            c.title = tr("AirBridge {0} is ready", r.version)
            c.body = tr("Open AirBridge to update. It takes a moment.")
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "airbridge-update", content: c, trigger: nil))
        }
    }

    /// Manual "Check for updates" is always available (automatic background checks remain guarded in DEBUG builds).
    var canCheck: Bool { true }
    /// The line under "Check for updates" in Settings.
    @Published private(set) var said = ""
    private var checking = false

    /// "Check for updates" in Settings: looks now, also with the switch off, and says what it found.
    func check() {
        guard !checking else { return }
        switch state { case .loading, .installing: return; default: break }
        checking = true
        said = tr("Looking…")
        let source = checkFrom
        Task {
            let found = await find(source)
            checking = false
            switch found {
            case .some(.some(let r)):
                said = tr("AirBridge {0} is ready", r.version)
                switch state { case .loading, .installing: break; default: release = r; state = .ready }
            case .some(.none): said = tr("AirBridge is up to date")
            case .none: said = tr("No connection. Try again in a moment.")
            }
        }
    }

    private nonisolated static func read(_ u: URL) async -> Data? {
        var q = URLRequest(url: u, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        q.setValue("AirBridge", forHTTPHeaderField: "User-Agent")
        guard let (d, a) = try? await URLSession.shared.data(for: q), (a as? HTTPURLResponse)?.statusCode == 200, d.count < 256 * 1024 else { return nil }
        return d
    }

    /// Until the next start (or the next day).
    func later() { job?.cancel(); job = nil; state = .none }

    private enum Trouble: Error { case wrong, place(String), room }

    func update() {
        guard let r = release else { return }
        switch state { case .loading, .installing: return; default: break }
        state = .loading(0)
        job = Task {
            do {
                let app = Bundle.main.bundleURL
                guard !app.path.contains("/AppTranslocation/"), FileManager.default.isWritableFile(atPath: app.deletingLastPathComponent().path) else {
                    throw Trouble.place(tr("Move AirBridge into Applications first, then try again."))
                }
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent("airbridge-update-\(UUID().uuidString)")
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                defer { try? FileManager.default.removeItem(at: dir) }
                let dmg = dir.appendingPathComponent("AirBridge.dmg")
                try await Self.download(r, to: dmg) { p in Task { @MainActor in if case .loading = Updater.shared.state { Updater.shared.state = .loading(p) } } }
                try Task.checkCancellation()
                state = .installing
                let fresh = app.deletingLastPathComponent().appendingPathComponent(".AirBridge-\(r.version).app")
                try await Self.unpack(dmg, in: dir, to: fresh, bundle: Bundle.main.bundleIdentifier ?? "")
                try Self.swap(app, with: fresh)
                NSApp.terminate(nil)
            } catch is CancellationError { state = .none
            } catch let e as URLError where e.code == .cancelled { state = .none
            } catch Trouble.wrong { state = .failed(tr("The download was not complete or not genuine, so it was thrown away."))
            } catch Trouble.place(let why) { state = .failed(why)
            } catch let e as CocoaError where e.code == .fileWriteOutOfSpace { state = .failed(tr("There isn't enough room on this Mac."))
            } catch { NSLog("[AirBridge] update: %@", "\(error)"); state = .failed(error is URLError ? "No connection to the download. Try again in a moment." : "It couldn't be put in place. Your current version keeps working.") }
        }
    }

    private nonisolated static func download(_ r: UpdateRelease, to file: URL, progress: @escaping @Sendable (Double) -> Void) async throws {
        var q = URLRequest(url: r.url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 30)
        q.setValue("AirBridge", forHTTPHeaderField: "User-Agent")
        let watch = Progress(r.size, progress)
        let (temp, a) = try await URLSession.shared.download(for: q, delegate: watch)
        guard (a as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        try FileManager.default.moveItem(at: temp, to: file)
        let read = try FileHandle(forReadingFrom: file)
        defer { try? read.close() }
        var sum = SHA256(), done: Int64 = 0
        while let part = try read.read(upToCount: 1 << 20), !part.isEmpty { sum.update(data: part); done += Int64(part.count) }
        guard done == r.size, sum.finalize().map({ String(format: "%02x", $0) }).joined() == r.sha256 else { throw Trouble.wrong }
    }

    /// How far the download is; one that turns out longer than it should be is stopped.
    private nonisolated final class Progress: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
        private let size: Int64, tell: @Sendable (Double) -> Void
        private var seen: NSKeyValueObservation?
        init(_ size: Int64, _ tell: @escaping @Sendable (Double) -> Void) { self.size = size; self.tell = tell }

        func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
            var shown = -1
            seen = task.observe(\.countOfBytesReceived) { [size, tell] t, _ in
                if t.countOfBytesReceived > size { t.cancel(); return }
                let p = Int(t.countOfBytesReceived * 100 / size)
                if p != shown { shown = p; tell(Double(p) / 100) }
            }
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {}
    }

    /// The app out of the disk image, beside this one, checked: whole, signed, and really AirBridge.
    private nonisolated static func unpack(_ dmg: URL, in dir: URL, to fresh: URL, bundle: String) async throws {
        let at = dir.appendingPathComponent("image")
        guard run("/usr/bin/hdiutil", ["attach", dmg.path, "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", at.path]) else { throw Trouble.wrong }
        defer { _ = run("/usr/bin/hdiutil", ["detach", at.path, "-force"]) }
        let app = at.appendingPathComponent("AirBridge.app")
        guard Bundle(url: app)?.bundleIdentifier == bundle, run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app.path]) else { throw Trouble.wrong }
        try? FileManager.default.removeItem(at: fresh)
        guard run("/usr/bin/ditto", [app.path, fresh.path]) else { try? FileManager.default.removeItem(at: fresh); throw CocoaError(.fileWriteUnknown) }
    }

    /// A small helper waits until this app is gone, puts the new one in its place (and the old one back if that fails), opens it.
    private static func swap(_ app: URL, with fresh: URL) throws {
        let script = """
        i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 100 ]; do sleep 0.2; i=$((i+1)); done
        old="$2.old"; rm -rf "$old"
        if mv "$2" "$old"; then if mv "$3" "$2"; then rm -rf "$old"; else mv "$old" "$2"; fi; fi
        open "$2"
        """
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", script, "airbridge-update", "\(ProcessInfo.processInfo.processIdentifier)", app.path, fresh.path]
        try p.run()
    }

    private nonisolated static func run(_ tool: String, _ args: [String]) -> Bool {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool); p.arguments = args
        p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return false }
        p.waitUntilExit()
        return p.terminationStatus == 0
    }
}

/// "AirBridge 3.5 is ready": a small card in the panel, gone with its ✕ until the next start.
struct UpdateCard: View {
    @ObservedObject private var u = Updater.shared

    var body: some View {
        if u.state != .none, let r = u.release {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline) {
                    Text(title(r)).font(.callout.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    if u.state != .installing {
                        Button { u.later() } label: { Image(systemName: "xmark").font(.caption) }.buttonStyle(.borderless).help(tr("Not now")).accessibilityLabel(tr("Not now"))
                    }
                }
                switch u.state {
                case .ready:
                    if !r.notes.isEmpty { Text(r.notes).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    Button(tr("Update ({0})", ByteCountFormatter.string(fromByteCount: r.size, countStyle: .file))) { u.update() }.controlSize(.regular).buttonStyle(.borderedProminent).tint(.primary.opacity(0.85))
                case .loading(let p): ProgressView(value: p).tint(.primary)
                case .failed(let why):
                    Text(why).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Button(tr("Try again")) { u.update() }
                default: EmptyView()
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.06)))
        }
    }

    private func title(_ r: UpdateRelease) -> String {
        switch u.state {
        case .loading: tr("Getting AirBridge {0}", r.version)
        case .installing: tr("Installing AirBridge {0}. It opens again by itself.", r.version)
        case .failed: tr("The update didn't work")
        default: tr("AirBridge {0} is ready", r.version)
        }
    }
}
