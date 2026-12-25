import AppKit
import Carbon.HIToolbox
import SwiftUI

/// A floating AirBridge panel you summon with a keyboard shortcut, so the app is reachable even when its menu bar
/// icon is hidden — which happens when an app with a long menu (Android Studio, IntelliJ) is frontmost on a notched
/// or narrow screen and macOS clips the status icons. It shows the same panel as the menu bar (`MenuView`), near the
/// top-right of the screen the pointer is on, and closes on Esc or when you click away.
///
/// The shortcut is a Carbon hot key (`RegisterEventHotKey`), which needs no Accessibility or Input Monitoring grant.
@MainActor final class HotkeyPanel: NSObject, NSWindowDelegate {
    static let shared = HotkeyPanel()

    static let enabledKey = "PanelHotkeyEnabled"
    static let keyCodeKey = "PanelHotkeyKeyCode"
    static let modsKey = "PanelHotkeyCarbonMods"

    /// Default: ⌃⌥⌘A.
    static let defaultKeyCode = UInt32(kVK_ANSI_A)
    static let defaultMods = UInt32(controlKey | optionKey | cmdKey)

    private var panel: NSPanel?
    private var hotKeyRef: EventHotKeyRef?
    private var handlerRef: EventHandlerRef?
    private var escMonitor: Any?

    var enabled: Bool {
        if UserDefaults.standard.object(forKey: Self.enabledKey) == nil { return true }
        return UserDefaults.standard.bool(forKey: Self.enabledKey)
    }
    var keyCode: UInt32 {
        let v = UInt32(UserDefaults.standard.integer(forKey: Self.keyCodeKey))
        return UserDefaults.standard.object(forKey: Self.keyCodeKey) == nil ? Self.defaultKeyCode : v
    }
    var carbonMods: UInt32 {
        let v = UInt32(UserDefaults.standard.integer(forKey: Self.modsKey))
        return UserDefaults.standard.object(forKey: Self.modsKey) == nil ? Self.defaultMods : v
    }

    // MARK: hot key

    func start() { registerHotKey() }

    /// Re-read the shortcut from settings and (re)install it. Call after the user changes it.
    func reload() { registerHotKey() }

    private func registerHotKey() {
        unregisterHotKey()
        guard enabled else { return }

        var eventType = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(GetApplicationEventTarget(), { _, event, userData in
            guard let userData else { return noErr }
            let me = Unmanaged<HotkeyPanel>.fromOpaque(userData).takeUnretainedValue()
            DispatchQueue.main.async { me.toggle() }
            return noErr
        }, 1, &eventType, selfPtr, &handlerRef)

        let id = EventHotKeyID(signature: OSType(0x41425247 /* "ABRG" */), id: 1)
        RegisterEventHotKey(keyCode, carbonMods, id, GetApplicationEventTarget(), 0, &hotKeyRef)
    }

    private func unregisterHotKey() {
        if let h = hotKeyRef { UnregisterEventHotKey(h); hotKeyRef = nil }
        if let h = handlerRef { RemoveEventHandler(h); handlerRef = nil }
    }

    // MARK: panel

    func toggle() {
        if let p = panel, p.isVisible { hide() } else { show() }
    }

    func show() {
        let p = panel ?? makePanel()
        panel = p
        // Size to the panel's current content (like the menu bar popover sizing on open).
        p.contentView?.layoutSubtreeIfNeeded()
        let fit = p.contentView?.fittingSize ?? NSSize(width: 320, height: 480)
        p.setContentSize(NSSize(width: 320, height: min(max(fit.height, 220), 760)))
        position(p)
        NSApp.activate(ignoringOtherApps: true)
        p.makeKeyAndOrderFront(nil)
        escMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] e in
            if e.keyCode == UInt16(kVK_Escape) { self?.hide(); return nil }
            return e
        }
    }

    func hide() {
        panel?.orderOut(nil)
        if let m = escMonitor { NSEvent.removeMonitor(m); escMonitor = nil }
    }

    private func makePanel() -> NSPanel {
        let host = NSHostingView(rootView: LanguageRoot { MenuView(model: .shared) })
        host.translatesAutoresizingMaskIntoConstraints = false

        let blur = NSVisualEffectView()
        blur.material = .popover
        blur.blendingMode = .behindWindow
        blur.state = .active
        blur.translatesAutoresizingMaskIntoConstraints = false

        let container = NSView()
        container.wantsLayer = true
        container.layer?.cornerRadius = 12
        container.layer?.masksToBounds = true
        container.layer?.borderWidth = 0.5
        container.layer?.borderColor = NSColor.white.withAlphaComponent(0.12).cgColor
        container.addSubview(blur)
        container.addSubview(host)
        NSLayoutConstraint.activate([
            blur.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            blur.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            blur.topAnchor.constraint(equalTo: container.topAnchor),
            blur.bottomAnchor.constraint(equalTo: container.bottomAnchor),
            host.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            host.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            host.topAnchor.constraint(equalTo: container.topAnchor),
            host.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])

        let p = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 320, height: 420),
                        styleMask: [.nonactivatingPanel, .titled, .fullSizeContentView],
                        backing: .buffered, defer: false)
        // Still shown while AirBridge is hidden (⌘H, or Hide Others in another app): the edge glow stayed away until a window of its own unhid it.
        p.canHide = false
        p.titleVisibility = .hidden
        p.titlebarAppearsTransparent = true
        p.standardWindowButton(.closeButton)?.isHidden = true
        p.standardWindowButton(.miniaturizeButton)?.isHidden = true
        p.standardWindowButton(.zoomButton)?.isHidden = true
        p.isMovableByWindowBackground = true
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.level = .floating
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        p.hidesOnDeactivate = false
        p.isFloatingPanel = true
        p.contentView = container
        p.delegate = self
        return p
    }

    /// Top-right of the screen the pointer is on, just under the menu bar — where people look for the icon.
    private func position(_ p: NSPanel) {
        let screen = NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? NSScreen.main ?? NSScreen.screens.first
        guard let vf = screen?.visibleFrame else { return }
        let size = p.frame.size
        let x = vf.maxX - size.width - 8
        let y = vf.maxY - size.height - 8
        p.setFrameOrigin(NSPoint(x: max(vf.minX + 8, x), y: y))
    }

    // Click away → close, like the menu bar popover.
    func windowDidResignKey(_ notification: Notification) { hide() }

    // MARK: shortcut display / change

    static func save(keyCode: UInt32, carbonMods: UInt32) {
        UserDefaults.standard.set(Int(keyCode), forKey: keyCodeKey)
        UserDefaults.standard.set(Int(carbonMods), forKey: modsKey)
    }

    var shortcutString: String { Self.shortcutString(keyCode: keyCode, carbonMods: carbonMods) }

    static func shortcutString(keyCode: UInt32, carbonMods: UInt32) -> String {
        var s = ""
        if carbonMods & UInt32(controlKey) != 0 { s += "⌃" }
        if carbonMods & UInt32(optionKey) != 0 { s += "⌥" }
        if carbonMods & UInt32(shiftKey) != 0 { s += "⇧" }
        if carbonMods & UInt32(cmdKey) != 0 { s += "⌘" }
        return s + keyLabel(keyCode)
    }

    /// US-layout key names for the common keys people choose for a shortcut.
    static func keyLabel(_ code: UInt32) -> String {
        let map: [UInt32: String] = [
            0:"A",1:"S",2:"D",3:"F",4:"H",5:"G",6:"Z",7:"X",8:"C",9:"V",11:"B",12:"Q",13:"W",14:"E",15:"R",
            16:"Y",17:"T",18:"1",19:"2",20:"3",21:"4",22:"6",23:"5",25:"9",26:"7",28:"8",29:"0",31:"O",32:"U",
            34:"I",35:"P",37:"L",38:"J",40:"K",45:"N",46:"M",49:tr("Space"),36:tr("Return"),48:"Tab",53:"Esc",
            43:",",47:".",44:"/",41:";",39:"'",33:"[",30:"]",42:"\\",50:"`",27:"-",24:"=",
        ]
        return map[code] ?? "key \(code)"
    }
}

/// Settings control: turn the shortcut on/off and change it by pressing a new combination.
struct HotkeySettingsRow: View {
    @AppStorage(HotkeyPanel.enabledKey) private var enabled = true
    @State private var recording = false
    @State private var monitor: Any?
    @State private var shown = HotkeyPanel.shared.shortcutString

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.xs) {
            Toggle(tr("Open with a keyboard shortcut"), isOn: $enabled)
                .onChange(of: enabled) { _, _ in HotkeyPanel.shared.reload() }
            if enabled {
                HStack {
                    Text(tr("Shortcut")).font(.callout).foregroundStyle(.secondary)
                    Spacer()
                    Button(recording ? tr("Press keys…") : shown) { startRecording() }
                        .controlSize(.small)
                        .monospaced()
                }
                Text(tr("Opens the AirBridge panel anywhere — even when the menu bar icon is hidden behind another app's menus."))
                    .font(.caption2).foregroundStyle(.secondary)
            }
        }
        .onDisappear { stopRecording() }
    }

    private func startRecording() {
        recording = true
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { e in
            if e.keyCode == UInt16(kVK_Escape) { stopRecording(); return nil }
            var m: UInt32 = 0
            if e.modifierFlags.contains(.command) { m |= UInt32(cmdKey) }
            if e.modifierFlags.contains(.option) { m |= UInt32(optionKey) }
            if e.modifierFlags.contains(.control) { m |= UInt32(controlKey) }
            if e.modifierFlags.contains(.shift) { m |= UInt32(shiftKey) }
            guard m != 0 else { return nil } // need at least one modifier, or it would fire while typing
            HotkeyPanel.save(keyCode: UInt32(e.keyCode), carbonMods: m)
            HotkeyPanel.shared.reload()
            shown = HotkeyPanel.shortcutString(keyCode: UInt32(e.keyCode), carbonMods: m)
            stopRecording()
            return nil
        }
    }

    private func stopRecording() {
        recording = false
        if let m = monitor { NSEvent.removeMonitor(m); monitor = nil }
    }
}
