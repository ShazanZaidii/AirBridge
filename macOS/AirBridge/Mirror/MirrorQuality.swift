import AppKit

/// How sharp and how smooth a shown screen is (§8.7 `mirror_start`), chosen in the mirror window's options menu. One
/// choice for every window, kept across starts. Auto: as sharp as the window shows it, as smooth as this Mac's screen
/// (up to 120 a second). A lower choice helps a slow Wi-Fi.
nonisolated enum MirrorQuality {
    enum Resolution: String, CaseIterable, Sendable {
        case auto, p1080, p720, p480
        /// The long and short side it may have at most; nil for Auto.
        var box: (long: Int, short: Int)? {
            switch self {
            case .auto: nil
            case .p1080: (1920, 1080)
            case .p720: (1280, 720)
            case .p480: (854, 480)
            }
        }
        var label: String {
            switch self {
            case .auto: tr("Auto")
            case .p1080: "1080p"
            case .p720: "720p"
            case .p480: "480p"
            }
        }
    }

    /// The standard rates to choose from; 0 is Auto.
    static let rates = [0, 120, 60, 30]
    static let resolutionKey = "mirror.resolution", fpsKey = "mirror.fps"
    /// Posted when either changes: open windows ask for the new picture.
    static let changed = Notification.Name("AirBridgeMirrorQualityChanged")

    static var resolution: Resolution {
        get { Resolution(rawValue: UserDefaults.standard.string(forKey: resolutionKey) ?? "") ?? .auto }
        set { UserDefaults.standard.set(newValue.rawValue, forKey: resolutionKey); NotificationCenter.default.post(name: changed, object: nil) }
    }

    /// The chosen rate, 0 for Auto.
    static var rate: Int {
        get { let r = UserDefaults.standard.integer(forKey: fpsKey); return rates.contains(r) ? r : 0 }
        set { UserDefaults.standard.set(newValue, forKey: fpsKey); NotificationCenter.default.post(name: changed, object: nil) }
    }

    /// Pictures a second to ask for on `screen`: the chosen rate, or Auto's, the screen's own (60, or 120 on ProMotion).
    @MainActor static func fps(on screen: NSScreen?) -> Int {
        rate > 0 ? rate : min(120, max(30, (screen ?? NSScreen.main)?.maximumFramesPerSecond ?? 60))
    }

    /// `w×h` (the window's pixels) made no larger than the chosen resolution, keeping its shape.
    static func fit(_ w: Int, _ h: Int) -> (w: Int, h: Int) {
        guard let box = resolution.box, w > 0, h > 0 else { return (w, h) }
        let k = min(1, Double(box.long) / Double(max(w, h)), Double(box.short) / Double(min(w, h)))
        return (Int(Double(w) * k) & ~1, Int(Double(h) * k) & ~1)
    }

    /// The bitrate to allow: 30 Mbit/s for a 1080p-sized picture at 60 a second, more for smoother, less for smaller.
    static func bitrate(w: Int, h: Int, fps: Int) -> Int {
        let pixels = min(1, Double(w * h) / (1920 * 1080))
        return Int(min(60_000_000, max(4_000_000, 30_000_000 * pixels * Double(fps) / 60)))
    }

    /// The longest side Pro mirroring may send (scrcpy `max_size`).
    static var proMaxSize: Int { resolution.box?.long ?? 1920 }

    /// "Resolution" and "Frame Rate" submenus for the options menu.
    @MainActor static func menuItems(on screen: NSScreen?) -> [NSMenuItem] {
        let res = NSMenuItem(title: tr("Resolution"), action: nil, keyEquivalent: "")
        let resMenu = NSMenu()
        for r in Resolution.allCases {
            let item = MenuAction(r.label) { resolution = r }
            item.state = r == resolution ? .on : .off
            resMenu.addItem(item)
        }
        res.submenu = resMenu
        let fpsItem = NSMenuItem(title: tr("Frame Rate"), action: nil, keyEquivalent: "")
        let fpsMenu = NSMenu()
        let own = min(120, max(30, (screen ?? NSScreen.main)?.maximumFramesPerSecond ?? 60))
        for r in rates {
            let item = MenuAction(r == 0 ? "\(tr("Auto")) (\(own) fps)" : "\(r) fps") { rate = r }
            item.state = r == rate ? .on : .off
            fpsMenu.addItem(item)
        }
        fpsItem.submenu = fpsMenu
        return [res, fpsItem]
    }
}
