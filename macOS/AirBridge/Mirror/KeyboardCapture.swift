import AppKit
import SwiftUI

/// The keyboard choices for showing another computer's screen, kept between launches.
@MainActor enum CastKeyboardPrefs {
    private static let d = UserDefaults.standard
    /// Full screen takes the whole keyboard, system shortcuts included (⌘Tab, ⌘Space, Mission Control).
    static var capture: Bool {
        get { d.object(forKey: "castCaptureKeyboard") as? Bool ?? true }
        set { d.set(newValue, forKey: "castCaptureKeyboard") }
    }
    static var style: KeyStyle {
        get { KeyStyle(rawValue: d.string(forKey: "castKeyStyle") ?? "") ?? .home }
        set { d.set(newValue.rawValue, forKey: "castKeyStyle") }
    }
    /// The guide has been shown for this pair of systems ("macos→linux").
    static func guideShown(_ to: String) -> Bool { (d.stringArray(forKey: "castKeyGuides") ?? []).contains("macos→\(to)") }
    static func setGuideShown(_ to: String) {
        var a = d.stringArray(forKey: "castKeyGuides") ?? []
        if !a.contains("macos→\(to)") { a.append("macos→\(to)") }
        d.set(a, forKey: "castKeyGuides")
    }
}

/// Takes the whole keyboard for a cast window in full screen: a keyboard event tap passes every key (⌘Tab, ⌘Space and
/// Mission Control keys included) to the window and keeps it from this Mac. ⌃⌥ pressed and released on their own give
/// the keyboard back. macOS never lets anyone take ⌘⌥Esc or keys typed into a password field, which is fine.
@MainActor final class KeyboardCapture {
    static let shared = KeyboardCapture()

    private var tap: CFMachPort?
    private var source: CFRunLoopSource?
    private weak var view: MirrorScreenView?
    private var onRelease: (() -> Void)?
    /// ⌃⌥ are down with nothing else pressed since: releasing them gives the keyboard back.
    private var armed = false

    var active: Bool { tap != nil }

    /// Starts sending every key to `view`. False when macOS won't allow it (Accessibility is off for AirBridge).
    func start(for view: MirrorScreenView, onRelease: @escaping () -> Void) -> Bool {
        if active { stop() }
        let mask = (1 << CGEventType.keyDown.rawValue) | (1 << CGEventType.keyUp.rawValue) | (1 << CGEventType.flagsChanged.rawValue)
        let callback: CGEventTapCallBack = { _, type, event, refcon in
            guard let refcon else { return Unmanaged.passUnretained(event) }
            let me = Unmanaged<KeyboardCapture>.fromOpaque(refcon).takeUnretainedValue()
            return MainActor.assumeIsolated { me.handle(type, event) }
        }
        guard let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
                                        eventsOfInterest: CGEventMask(mask), callback: callback,
                                        userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return false }
        let s = CFMachPortCreateRunLoopSource(nil, t, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), s, .commonModes)
        CGEvent.tapEnable(tap: t, enable: true)
        tap = t
        source = s
        self.view = view
        self.onRelease = onRelease
        armed = false
        // Accessibility can be turned off while every key is held here: give the keyboard back at once (#49).
        trustWatch = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            // The live check: AXIsProcessTrusted() alone keeps saying yes after the switch is off (see Controller.canStillTap).
            MainActor.assumeIsolated { if !Controller.canStillTap() || !AXIsProcessTrusted() { KeyboardCapture.shared.accessibilityLost() } }
        }
        return true
    }

    func stop() {
        trustWatch?.invalidate()
        trustWatch = nil
        if let t = tap { CGEvent.tapEnable(tap: t, enable: false); CFMachPortInvalidate(t) }
        if let s = source { CFRunLoopRemoveSource(CFRunLoopGetMain(), s, .commonModes) }
        tap = nil
        source = nil
        view = nil
        onRelease = nil
    }

    /// Accessibility was turned off: the tap can't serve the keys any more, so it goes and the keyboard is this Mac's again.
    func accessibilityLost() {
        guard active else { return }
        let release = onRelease
        stop()
        release?()
    }
    private var trustWatch: Timer?

    private func handle(_ type: CGEventType, _ event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            // Turned off because Accessibility was taken away: never switch it back on then (#49).
            guard Controller.canStillTap(), AXIsProcessTrusted() else { accessibilityLost(); return Unmanaged.passUnretained(event) }
            if let t = tap { CGEvent.tapEnable(tap: t, enable: true) }
            return Unmanaged.passUnretained(event)
        }
        // Only while the cast window has the keyboard; anything else (a dialog in front) gets its keys as usual.
        guard let view, let w = view.window, w.isKeyWindow, let e = NSEvent(cgEvent: event) else {
            return Unmanaged.passUnretained(event)
        }
        if type == .flagsChanged {
            let f = e.modifierFlags.intersection([.control, .option, .command, .shift])
            if f == [.control, .option] { armed = true }
            else if f.isEmpty, armed {
                armed = false
                view.capturedKey(e)
                let release = onRelease
                stop()
                release?()
                return nil
            } else if f.contains(.command) || f.contains(.shift) { armed = false }
        } else if type == .keyDown {
            armed = false
        }
        // esc three times: out of full screen, keyboard and mouse back here. The first two still go over, it may need them.
        if type == .keyDown, e.keyCode == 0x35, !e.isARepeat {
            let now = ProcessInfo.processInfo.systemUptime
            escapes = escapes.filter { now - $0 < 0.9 } + [now]
            if escapes.count >= 3 {
                escapes = []
                view.releaseComputerKeys()
                if w.styleMask.contains(.fullScreen) { w.toggleFullScreen(nil) }
                return nil
            }
        }
        view.capturedKey(e)
        return nil
    }
    private var escapes: [TimeInterval] = []
}

// MARK: - Guide

/// Shown the first time a computer of a kind is shown full screen (and from the menus): how this Mac's keys work there,
/// the switch to capture the keyboard, and how to give it back.
@MainActor final class KeyboardGuideWindow {
    static let shared = KeyboardGuideWindow()
    private var panel: NSPanel?
    private var closeObserver: NSObjectProtocol?
    var isOpen: Bool { panel?.isVisible ?? false }

    func show(name: String, platform: String, onChange: @escaping () -> Void) {
        panel?.close()
        let p = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 520, height: 470),
                        styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        p.titleVisibility = .hidden
        p.titlebarAppearsTransparent = true
        p.isMovableByWindowBackground = true
        p.appearance = NSAppearance(named: .darkAqua)
        p.isReleasedWhenClosed = false
        p.level = .floating
        p.collectionBehavior = [.fullScreenAuxiliary, .moveToActiveSpace]
        let view = KeyboardGuideView(name: name, platform: platform, onChange: onChange, onDone: { [weak p] in p?.close() })
        let host = NSHostingView(rootView: view)
        p.contentView = host
        p.setContentSize(host.fittingSize)
        p.center()
        NSApp.activate(ignoringOtherApps: true)
        p.makeKeyAndOrderFront(nil)
        panel = p
        CastKeyboardPrefs.setGuideShown(platform)
        // Closed: the cast window takes the keyboard (back) if it should.
        if let o = closeObserver { NotificationCenter.default.removeObserver(o) }
        closeObserver = NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: p, queue: .main) { _ in
            DispatchQueue.main.async { onChange() }
        }
    }
}

private struct KeyboardGuideView: View {
    let name: String
    let platform: String
    let onChange: () -> Void
    let onDone: () -> Void
    @State private var capture = CastKeyboardPrefs.capture
    @State private var style = CastKeyboardPrefs.style

    private var system: String { platform == "windows" ? "Windows" : platform == "linux" ? "Linux" : "Mac" }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 4) {
                Text(tr("Your keyboard on {0}", name)).font(.system(size: 20, weight: .semibold))
                Text(tr("This Mac's keys, working the {0} way.", system)).font(.system(size: 13)).foregroundStyle(.secondary)
            }
            Toggle(isOn: $capture) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(tr("Capture the keyboard in full screen")).font(.system(size: 13, weight: .medium))
                    Text(capture ? tr("⌘Tab, ⌘Space and every other shortcut go to {0}.", name)
                         : tr("Typing works; shortcuts this Mac uses itself (⌘Tab, ⌘Space) stay on this Mac."))
                        .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            .toggleStyle(.switch)
            .onChange(of: capture) { _, v in CastKeyboardPrefs.capture = v; onChange() }
            Picker("", selection: $style) {
                Text(tr("Shortcuts like this Mac")).tag(KeyStyle.home)
                Text(tr("Keys as printed")).tag(KeyStyle.printed)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .onChange(of: style) { _, v in CastKeyboardPrefs.style = v; onChange() }
            VStack(spacing: 0) {
                ForEach(Array(KeyGuide.rows(from: "macos", to: platform, style: style).enumerated()), id: \.offset) { i, row in
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        Text(row.here).font(.system(size: 12, weight: .medium, design: .rounded))
                            .frame(width: 170, alignment: .leading)
                        Text(row.there).font(.system(size: 12)).foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.vertical, 7).padding(.horizontal, 12)
                    .background(i % 2 == 0 ? Color.white.opacity(0.04) : .clear)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color.white.opacity(0.08)))
            Text(tr("Press esc three times to leave full screen. ⌃⌥ on their own only give the keyboard back to this Mac; click the screen to capture it again. Leaving full screen gives it back too. These choices are also in the View menu."))
                .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(tr("Done"), action: onDone).keyboardShortcut(.defaultAction).controlSize(.large)
            }
        }
        .padding(24)
        .frame(width: 520)
        .background(.ultraThinMaterial)
        .background(Color(white: 0.09).opacity(0.6))
    }
}
