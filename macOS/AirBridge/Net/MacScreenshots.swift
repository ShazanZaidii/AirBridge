import AppKit
import Darwin
import Foundation

/// Watches macOS's screenshot folder and copies newly saved screenshots to the clipboard without touching the saved file.
/// Off by default so first launch never triggers a Desktop Folder permission prompt before the user opts in.
nonisolated final class MacScreenshots: @unchecked Sendable {
    static let shared = MacScreenshots()

    static let enabledKey = "MacScreenshotsToClipboard"
    static var enabled: Bool { UserDefaults.standard.bool(forKey: enabledKey) }

    private let queue = DispatchQueue(label: "com.shazan.airbridge.screenshots", qos: .utility)
    private let workQueue = DispatchQueue(label: "com.shazan.airbridge.screenshots.work", qos: .utility, attributes: .concurrent)

    private var source: DispatchSourceFileSystemObject?
    private var watchedPath: String?
    private var known: Set<String> = []
    private var observing = false

    func start() {
        queue.async { [self] in
            if !observing {
                observing = true
                NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: nil) { [weak self] _ in
                    guard let self, Self.enabled else { return }
                    self.queue.async { self.recheckFolder(forceReopen: false) }
                }
            }
            guard Self.enabled else { return }
            recheckFolder(forceReopen: false)
        }
    }

    func settingChanged() {
        queue.async { [self] in
            if Self.enabled {
                recheckFolder(forceReopen: false)
            } else {
                stopWatching()
            }
        }
    }

    private func stopWatching() {
        source?.cancel()
        source = nil
        watchedPath = nil
        known = []
    }

    private func recheckFolder(forceReopen: Bool) {
        guard Self.enabled else { stopWatching(); return }
        let folder = DropItems.screenshotFolder.standardizedFileURL
        let path = folder.path
        if !forceReopen, source != nil, watchedPath == path { return }

        let preserveKnown = forceReopen && watchedPath == path
        let priorKnown = known

        source?.cancel()
        source = nil
        watchedPath = nil

        let fd = open(path, O_EVTONLY)
        guard fd >= 0 else { return }

        if preserveKnown {
            known = priorKnown
        } else {
            known = Set((try? FileManager.default.contentsOfDirectory(atPath: path)) ?? [])
        }

        let src = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .rename], queue: queue)
        src.setEventHandler { [weak self, weak src] in
            guard let self, let src else { return }
            let flags = src.data
            if flags.contains(.rename) {
                self.recheckFolder(forceReopen: true)
                return
            }
            if flags.contains(.write) {
                self.scan(folder)
            }
        }
        src.setCancelHandler {
            close(fd)
        }
        source = src
        watchedPath = path
        src.resume()

        if preserveKnown {
            scan(folder)
        }
    }

    private func scan(_ folder: URL) {
        guard Self.enabled else { stopWatching(); return }
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: folder.path) else { return }
        let current = Set(names)
        let added = current.subtracting(known)
        known = current
        for name in added where !name.hasPrefix(".") {
            let url = folder.appendingPathComponent(name)
            guard ClipboardImages.isImage(url) else { continue }
            workQueue.async { Self.processCandidate(url) }
        }
    }

    private static func processCandidate(_ url: URL) {
        // Wait for macOS to finish writing the file (read-only: never modify or remove the saved screenshot).
        var lastSize = fileSize(url)
        for _ in 0..<8 {
            Thread.sleep(forTimeInterval: 0.2)
            guard enabled else { return }
            let size = fileSize(url)
            if size > 0, size == lastSize { break }
            lastSize = size
        }
        guard lastSize > 0 else { return }

        let vals = try? url.resourceValues(forKeys: [.isRegularFileKey, .creationDateKey, .contentModificationDateKey])
        guard vals?.isRegularFile == true else { return }
        guard let ts = vals?.contentModificationDate ?? vals?.creationDate,
              abs(Date().timeIntervalSince(ts)) <= 15 else { return }
        guard isScreenCapture(url) else { return }
        guard let png = ClipboardImages.pngData(for: url), !png.isEmpty else { return }

        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                guard Self.enabled else { return }
                ClipboardSync.shared.putLocalImage(png)
            }
        }
    }

    private static func fileSize(_ url: URL) -> Int64 {
        let v = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        guard v?.isRegularFile == true, let sz = v?.fileSize else { return -1 }
        return Int64(sz)
    }

    /// True if macOS tagged `url` with `com.apple.metadata:kMDItemIsScreenCapture` = true / 1.
    static func isScreenCapture(_ url: URL) -> Bool {
        let attr = "com.apple.metadata:kMDItemIsScreenCapture"
        let size = url.withUnsafeFileSystemRepresentation { path in
            path.map { getxattr($0, attr, nil, 0, 0, 0) } ?? -1
        }
        guard size > 0, size <= 4096 else { return false }
        var buf = Data(count: size)
        let read = url.withUnsafeFileSystemRepresentation { path in
            buf.withUnsafeMutableBytes { ptr in
                path.map { getxattr($0, attr, ptr.baseAddress, size, 0, 0) } ?? -1
            }
        }
        guard read == size else { return false }
        guard let plist = try? PropertyListSerialization.propertyList(from: buf, options: [], format: nil) else {
            return false
        }
        if let b = plist as? Bool { return b }
        if let n = plist as? NSNumber { return n.intValue == 1 }
        return false
    }
}
