import AVFoundation
import CoreMedia
import Observation
import UIKit

/// One display advertised by a multi-display source (§8.7 `mirror_info.displays`).
nonisolated struct MirrorDisplay: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let w: Int
    let h: Int
}

/// Shows another device's screen on this iPhone (§8.7, this iPhone as `mirror_sink`): asks for the stream, decodes it in
/// hardware and acks every frame, so a slow link makes the source skip frames instead of queueing them. Network callbacks
/// arrive on any thread; decoding runs on `queue`; what the screen shows lives on the main actor.
@MainActor @Observable final class ScreenSession {
    enum Phase: Equatable { case connecting, waitingForConsent, streaming, stopped(String) }

    private(set) var phase = Phase.connecting
    /// The other screen's size in its own pixels.
    private(set) var display = CGSize(width: 16, height: 10)
    private(set) var hasPicture = false
    /// A phone says whether it takes input right now (§8.7 `mirror_state`); computers always do when they advertise it.
    private(set) var control = true
    private(set) var locked = false
    /// Available displays when the source has more than one (§8.7 `mirror_info.displays`).
    private(set) var displays: [MirrorDisplay] = []
    /// The display currently being mirrored (§8.7 `mirror_info.displayId`).
    private(set) var currentDisplayId: String? = nil
    /// The display the user asked for, kept across quality and size restarts.
    private(set) var requestedDisplayId: String? = nil

    let peerId: String
    let layer = AVSampleBufferDisplayLayer()
    private let core: ScreenCore
    private var watchdog: DispatchWorkItem?

    init(peerId: String, displayId: String? = nil) {
        self.peerId = peerId
        self.requestedDisplayId = displayId
        core = ScreenCore(peerId: peerId, layer: layer)
        layer.videoGravity = .resize
        core.onPicture = { [weak self] in onMain { self?.hasPicture = true } }
    }

    func start() {
        watchdog?.cancel()
        watchdog = nil
        phase = .connecting
        hasPicture = false
        let px = Identity.screenPixels
        // The long side of this screen at its own resolution is the sharpest picture it can show; more allows zooming in.
        // A chosen resolution caps it (the square box fits either shape of the other screen).
        let side = min(2560, max(px.w, px.h), MirrorQuality.resolution.longSide ?? .max)
        let fps = MirrorQuality.fps
        core.begin()
        var msg: [String: Any] = ["t": "mirror_start", "codecs": ["h264", "hevc"], "maxW": side, "maxH": side,
                                  "fps": fps, "bitrate": MirrorQuality.bitrate(side: side, fps: fps), "ackEvery": 1]
        if let displayId = requestedDisplayId { msg["displayId"] = displayId }
        let ok = PeerManager.shared.send(to: peerId, msg)
        guard ok else { phase = .stopped(tr("This device isn't connected")); return }
        let w = DispatchWorkItem { [weak self] in
            guard let self, self.phase == .connecting else { return }
            self.finish(tr("It didn't answer. Check that AirBridge is open there."))
            PeerManager.shared.send(to: self.peerId, ["t": "mirror_stop"])
        }
        watchdog = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 8, execute: w)
    }

    func restart() {
        watchdog?.cancel()
        watchdog = nil
        core.end()
        start()
    }

    func selectDisplay(_ id: String) {
        guard requestedDisplayId != id || currentDisplayId != id else { return }
        requestedDisplayId = id
        restart()
    }

    func stop() {
        watchdog?.cancel()
        if case .stopped = phase {} else { PeerManager.shared.send(to: peerId, ["t": "mirror_stop"]) }
        core.end()
    }

    func gone() { finish("Disconnected") }

    private func finish(_ why: String) {
        if case .stopped = phase { return }
        watchdog?.cancel()
        phase = .stopped(why)
        core.end()
    }

    func receive(_ t: String, _ m: [String: Any]) {
        if case .stopped = phase { return }
        switch t {
        case "mirror_wait":
            phase = .waitingForConsent
        case "mirror_info":
            guard let w = m.int("w"), let h = m.int("h"), w > 0, h > 0 else { return }
            watchdog?.cancel()
            watchdog = nil
            let d = m["display"] as? [String: Any]
            display = CGSize(width: d?.int("w") ?? w, height: d?.int("h") ?? h)
            if let raw = m["displays"] as? [[String: Any]] {
                displays = raw.compactMap { item in
                    guard let id = item.str("id"), !id.isEmpty,
                          let dw = item.int("w"), let dh = item.int("h"), dw > 0, dh > 0 else { return nil }
                    let rawName = item.str("name")?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let name = (rawName?.isEmpty == false) ? rawName! : id
                    return MirrorDisplay(id: id, name: name, w: dw, h: dh)
                }
            } else {
                displays = []
            }
            currentDisplayId = m.str("displayId")
            if let req = requestedDisplayId, !displays.contains(where: { $0.id == req }) {
                requestedDisplayId = nil
            }
            phase = .streaming
            core.configure(codec: MirrorCodec(rawValue: m.str("codec") ?? "") ?? .h264)
        case "mirror_state":
            if let c = m.bool("control") { control = c }
            if let l = m.bool("locked") { locked = l }
        case "mirror_stop":
            switch m.str("reason") {
            case "locked": finish(tr("The phone is locked"))
            case "user": finish(tr("Stopped on the other device"))
            case "replaced": finish(tr("Another device is showing this screen"))
            case "denied": finish(tr("Not allowed on the other device"))
            case "timeout": finish(tr("Nobody allowed it on the other device"))
            case "no ack": finish(tr("The connection was too slow"))
            default: finish(tr("The other device stopped sharing its screen"))
            }
        case "error":
            switch m.str("code") {
            case "mirror_permission":
                finish(m.str("reason") == nil ? tr("Screen recording is off for AirBridge on that computer. Allow it there, then try again.") : tr("Not allowed on the other device"))
            case "mirror_codec": finish(tr("That device can't encode its screen"))
            default: break
            }
        default: break
        }
    }

    nonisolated func frame(_ d: Data) { core.frame(d) }
}

/// The decoding half of a `ScreenSession`.
nonisolated final class ScreenCore: @unchecked Sendable {
    private let peerId: String
    private let layer: AVSampleBufferDisplayLayer
    private let queue = DispatchQueue(label: "com.shazan.airbridge.screen", qos: .userInteractive)
    private var decoder: MirrorDecoder?
    private var running = false
    private var lastKey = 0.0
    private var shown = false
    var onPicture: (() -> Void)?

    init(peerId: String, layer: AVSampleBufferDisplayLayer) { self.peerId = peerId; self.layer = layer }

    func begin() { queue.async { self.running = true; self.shown = false } }

    func end() {
        queue.async {
            self.running = false
            self.decoder?.invalidate()
            self.decoder = nil
        }
    }

    func configure(codec: MirrorCodec) {
        queue.async { [self] in
            guard running else { return }
            if decoder?.codec != codec {
                decoder?.invalidate()
                decoder = MirrorDecoder(codec: codec) { [weak self] image, _ in self?.show(image) }
            }
            askKey(force: true)
        }
    }

    /// `0x03 | u64 pts | flags | Annex-B` (§8.7).
    func frame(_ d: Data) {
        queue.async { [self] in
            guard running, d.count > 10, let decoder else { return }
            let b = d.startIndex
            var pts: UInt64 = 0
            for i in 1...8 { pts = pts << 8 | UInt64(d[b + i]) }
            PeerManager.shared.send(to: peerId, ["t": "mirror_ack", "pts": Int64(bitPattern: pts)])
            if decoder.decode(d.subdata(in: (b + 10)..<d.endIndex), ptsUs: pts, keyframe: d[b + 9] & 1 != 0) == .needKeyframe { askKey(force: false) }
        }
    }

    private func askKey(force: Bool) {
        let now = CACurrentMediaTimeCompat()
        guard force || now - lastKey > 0.5 else { return }
        lastKey = now
        PeerManager.shared.send(to: peerId, ["t": "mirror_key"])
    }

    /// Shows a decoded picture at once (no presentation clock: the newest frame is the right one).
    private func show(_ image: CVPixelBuffer) {
        var fd: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: image, formatDescriptionOut: &fd) == noErr, let fd else { return }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()), decodeTimeStamp: .invalid)
        var sb: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: image, formatDescription: fd, sampleTiming: &timing,
                                                       sampleBufferOut: &sb) == noErr, let sb else { return }
        if let list = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: true), CFArrayGetCount(list) > 0 {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(list, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(dict, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                                 Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        }
        let r = layer.sampleBufferRenderer
        if r.status == .failed || r.requiresFlushToResumeDecoding { r.flush(); askKey(force: false) }
        r.enqueue(sb)
        if !shown { shown = true; onPicture?() }
    }
}

/// How sharp and how smooth a shown screen is (§8.7 `mirror_start`), chosen in Screen mode's ••• menu and kept for every
/// computer. Auto: as sharp as this screen, as smooth as it (120 on ProMotion). The same rules as the other apps.
enum MirrorQuality {
    enum Resolution: String, CaseIterable, Identifiable {
        case auto, p1080 = "1080p", p720 = "720p", p480 = "480p"
        var id: String { rawValue }
        /// The longest side it may have, nil for Auto.
        var longSide: Int? {
            switch self {
            case .auto: nil
            case .p1080: 1920
            case .p720: 1280
            case .p480: 854
            }
        }
        var label: String { self == .auto ? tr("Auto") : rawValue }
    }
    static let resolutionKey = "MirrorResolution", fpsKey = "MirrorFps"
    /// The standard rates to choose from; 0 is Auto.
    static let rates = [0, 120, 60, 30]

    static var resolution: Resolution { Resolution(rawValue: UserDefaults.standard.string(forKey: resolutionKey) ?? "") ?? .auto }
    /// This screen's own rate: 60, or 120 with ProMotion.
    static var ownFps: Int { min(120, max(30, UIScreen.main.maximumFramesPerSecond)) }
    static var fps: Int {
        let r = UserDefaults.standard.integer(forKey: fpsKey)
        return rates.contains(r) && r > 0 ? r : ownFps
    }

    /// 16 Mbit/s for this screen's own size at 60 a second, more for smoother, less for smaller.
    static func bitrate(side: Int, fps: Int) -> Int {
        let k = min(1, Double(side) / 2560)
        return Int(min(40_000_000, max(4_000_000, 16_000_000 * k * k * Double(fps) / 60)))
    }
}
