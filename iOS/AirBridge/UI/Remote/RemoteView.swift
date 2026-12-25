import SwiftUI

/// This iPhone as a remote for one device: trackpad and keyboard, its live screen, slides and media.
struct RemoteView: View {
    enum Mode: String, CaseIterable, Identifiable {
        case trackpad, screen, slides, media
        var id: String { rawValue }
        var title: String { switch self { case .trackpad: tr("Trackpad"); case .screen: tr("Screen"); case .slides: "Slides"; case .media: tr("Media") } }
        var symbol: String {
            switch self {
            case .trackpad: "rectangle.and.hand.point.up.left"
            case .screen: "display"
            case .slides: "play.rectangle"
            case .media: "speaker.wave.2"
            }
        }
    }

    let peer: PeerInfo
    @State var mode: Mode
    @Environment(\.dismiss) private var dismiss
    @Environment(\.verticalSizeClass) private var vertical
    @Environment(AppModel.self) private var model
    @State private var hub = RemoteHub.shared
    @State private var input: RemoteInput
    @State private var mods = StickyMods()
    @State private var typing = false
    @AppStorage("RemoteSpeed") private var speed = 2.2
    @AppStorage("RemoteNaturalScroll") private var natural = true
    @AppStorage("RemoteVolumeButtons") private var volumeButtons = false
    @AppStorage(MirrorQuality.resolutionKey) private var resolution = MirrorQuality.Resolution.auto.rawValue
    @AppStorage(MirrorQuality.fpsKey) private var frameRate = 0

    init(peer: PeerInfo, mode: Mode? = nil) {
        self.peer = peer
        _mode = State(initialValue: mode ?? (peer.takesInput ? .trackpad : .screen))
        _input = State(initialValue: RemoteInput(peerId: peer.id, platform: peer.platform))
    }

    private var modes: [Mode] {
        Mode.allCases.filter {
            switch $0 {
            case .screen: peer.showsScreen
            case .slides: peer.takesInput && peer.isComputer
            default: peer.takesInput
            }
        }
    }

    private var connected: Bool { model.readyPeers.contains { $0.id == peer.id } }

    var body: some View {
        VStack(spacing: 0) {
            bar
            ZStack(alignment: .top) {
                content
                if let b = hub.busy {
                    ToastView(text: tr("{0} is controlling it right now", b)).padding(.top, 10)
                } else if !connected {
                    ToastView(text: tr("{0} disconnected", peer.name)).padding(.top, 10)
                }
            }
            if typing { KeyRow(input: input, mods: mods, platform: peer.platform) }
        }
        .background(mode == .screen ? AnyView(Color.black.ignoresSafeArea()) : AnyView(PageBackground()))
        .background(KeyCatcher(input: input, mods: mods, active: $typing).frame(width: 1, height: 1).opacity(0.01))
        .background { if volumeButtons, peer.takesInput { VolumeButtons { up in input.action(up ? "vol_up" : "vol_down") } } }
        .persistentSystemOverlays(.hidden)
        .statusBarHidden(mode == .screen)
        .onAppear {
            UIApplication.shared.isIdleTimerDisabled = true
            modeChanged()
            #if DEBUG
            // Test hook: `-AirBridgeRemoteMove <points>` moves the other device's pointer right by that much, once.
            let d = UserDefaults.standard.double(forKey: "AirBridgeRemoteMove")
            if d != 0 { DispatchQueue.main.asyncAfter(deadline: .now() + 2) { input.move(dx: d, dy: 0) } }
            #endif
        }
        .onChange(of: mode) { _, _ in modeChanged() }
        // Another resolution or frame rate: the screen is asked for again, keeping any chosen display.
        .onChange(of: resolution) { _, _ in if mode == .screen { restartScreen() } }
        .onChange(of: frameRate) { _, _ in if mode == .screen { restartScreen() } }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
            input.releaseAll()
            hub.close()
        }
    }

    private func restartScreen() {
        if let s = hub.screen, s.peerId == peer.id {
            s.restart()
        } else {
            hub.open(ScreenSession(peerId: peer.id))
        }
    }

    private func modeChanged() {
        if mode == .screen { hub.open(ScreenSession(peerId: peer.id)) } else { hub.close() }
        if mode == .slides || mode == .media { typing = false }
    }

    // MARK: Top bar

    private var bar: some View {
        HStack(spacing: 10) {
            Button { dismiss() } label: { BarIcon(symbol: "chevron.down") }.accessibilityLabel(tr("Close"))
            if vertical == .compact || modes.count < 2 {
                Text(peer.name).font(.system(size: 15, weight: .semibold)).foregroundStyle(Ink.text).lineLimit(1)
            }
            Spacer(minLength: 0)
            if modes.count > 1 {
                HStack(spacing: 2) {
                    ForEach(modes) { m in
                        Button { mode = m } label: {
                            Image(systemName: m.symbol).font(.system(size: 15, weight: .medium))
                                .foregroundStyle(mode == m ? Ink.onPill : Ink.secondary)
                                .frame(width: 46, height: 34)
                                .background(mode == m ? Ink.pill : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .accessibilityLabel(m.title)
                        .accessibilityAddTraits(mode == m ? .isSelected : [])
                    }
                }
                .padding(3)
                .background(Ink.surface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
            }
            Spacer(minLength: 0)
            if peer.takesInput, mode == .trackpad || mode == .screen {
                Button { typing.toggle() } label: { BarIcon(symbol: typing ? "keyboard.chevron.compact.down" : "keyboard") }
                    .accessibilityLabel(typing ? tr("Hide keyboard") : tr("Keyboard"))
            }
            Menu {
                if mode == .screen {
                    if let session = hub.screen, session.displays.count > 1 {
                        Menu(tr("Display")) {
                            ForEach(session.displays) { d in
                                Button {
                                    session.selectDisplay(d.id)
                                } label: {
                                    if session.currentDisplayId == d.id {
                                        Label("\(d.name) (\(d.w)×\(d.h))", systemImage: "checkmark")
                                    } else {
                                        Text("\(d.name) (\(d.w)×\(d.h))")
                                    }
                                }
                            }
                        }
                    }
                    Section(tr("Resolution")) {
                        Picker(tr("Resolution"), selection: $resolution) {
                            ForEach(MirrorQuality.Resolution.allCases) { r in Text(r.label).tag(r.rawValue) }
                        }
                    }
                    Section(tr("Frame rate")) {
                        Picker(tr("Frame rate"), selection: $frameRate) {
                            ForEach(MirrorQuality.rates, id: \.self) { f in Text(f == 0 ? "\(tr("Auto")) (\(MirrorQuality.ownFps) fps)" : "\(f) fps").tag(f) }
                        }
                    }
                }
                if peer.takesInput {
                    Section(tr("Pointer speed")) {
                        Picker(tr("Pointer speed"), selection: $speed) { Text(tr("Slow")).tag(1.4); Text(tr("Normal")).tag(2.2); Text(tr("Fast")).tag(3.2) }
                    }
                    Toggle(tr("Natural scrolling"), isOn: $natural)
                    Toggle(tr("Volume buttons control {0}", peer.name), isOn: $volumeButtons)
                    if peer.isComputer {
                        Section {
                            Button { input.action("lock") } label: { Label(tr("Lock the screen"), systemImage: "lock") }
                            Button { input.action("screenshot") } label: { Label(tr("Take a screenshot"), systemImage: "camera.viewfinder") }
                            Button { input.action("spotlight") } label: { Label(tr("Search"), systemImage: "magnifyingglass") }
                        }
                    }
                }
            } label: { BarIcon(symbol: "ellipsis") }
                .accessibilityLabel(tr("More"))
        }
        .padding(.horizontal, 14).padding(.vertical, 8)
    }

    @ViewBuilder private var content: some View {
        switch mode {
        case .trackpad: trackpad
        case .screen: screen
        case .slides: SlidesPad(input: input, platform: peer.platform)
        case .media: MediaPad(input: input, platform: peer.platform)
        }
    }

    private var trackpad: some View {
        VStack(spacing: 10) {
            ZStack {
                RoundedRectangle(cornerRadius: 26, style: .continuous).fill(Ink.surface.opacity(0.75))
                    .overlay(RoundedRectangle(cornerRadius: 26, style: .continuous).strokeBorder(Ink.hairline, lineWidth: 1))
                if !typing, vertical != .compact {
                    VStack(spacing: 7) {
                        Text(peer.name).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.secondary)
                        Text(tr("Two fingers scroll and right-click. Tap, then hold to drag.\nThree fingers switch apps and desktops."))
                            .font(.system(size: 12.5)).foregroundStyle(Ink.tertiary).multilineTextAlignment(.center)
                    }
                    .allowsHitTesting(false)
                }
                TrackpadSurface(input: input, speed: speed, naturalScroll: natural)
            }
            if !typing, vertical != .compact { TrackpadActions(input: input, platform: peer.platform) }
        }
        .padding(.horizontal, 14).padding(.bottom, 10)
    }

    private var screen: some View {
        ZStack {
            if let s = hub.screen {
                ScreenSurface(session: s, input: input, naturalScroll: natural, canControl: peer.takesInput && s.control)
                switch s.phase {
                case .connecting: waiting(tr("Opening {0}'s screen…", peer.name), spinner: true)
                case .waitingForConsent: waiting(tr("Allow it on {0}", peer.name), spinner: true)
                case .streaming:
                    if !s.hasPicture { waiting(tr("Opening {0}'s screen…", peer.name), spinner: true) }
                    else if peer.platform == "android", !s.control {
                        VStack { Spacer(); ToastView(text: tr("View only. Turn on Universal Control in AirBridge on {0} to control it.", peer.name)).padding(.bottom, 14) }
                    }
                case .stopped(let why):
                    VStack(spacing: 16) {
                        Text(why).font(.system(size: 15)).foregroundStyle(Ink.secondary).multilineTextAlignment(.center)
                        Button(tr("Try again")) { s.restart() }.buttonStyle(PillButtonStyle()).frame(maxWidth: 200)
                    }
                    .padding(30)
                }
            }
        }
        .overlay(alignment: .bottom) {
            if peer.platform == "android", peer.takesInput, hub.screen?.phase == .streaming, hub.screen?.control == true {
                HStack(spacing: 34) {
                    navButton("chevron.left", tr("Back"), "back"); navButton("circle", tr("Home"), "home"); navButton("square", tr("Recent apps"), "recents")
                }
                .padding(.horizontal, 22).padding(.vertical, 6)
                .background(.ultraThinMaterial, in: Capsule())
                .padding(.bottom, 8)
            }
        }
    }

    private func navButton(_ symbol: String, _ label: String, _ action: String) -> some View {
        Button { input.action(action) } label: { Image(systemName: symbol).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text).frame(width: 44, height: 36) }
            .accessibilityLabel(label)
    }

    private func waiting(_ text: String, spinner: Bool) -> some View {
        VStack(spacing: 14) {
            if spinner { ProgressView().tint(Ink.text) }
            Text(text).font(.system(size: 15)).foregroundStyle(Ink.secondary)
        }
    }
}

struct BarIcon: View {
    let symbol: String
    var body: some View {
        Image(systemName: symbol).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
            .frame(width: 40, height: 40).contentShape(Rectangle())
    }
}

/// What a trackpad can't say with a gesture, one tap away.
private struct TrackpadActions: View {
    let input: RemoteInput
    let platform: String

    private var items: [(String, String, String)] {
        switch platform {
        case "android": [("chevron.left", "Back", "back"), ("circle", "Home", "home"), ("square", "Recents", "recents"), ("bell", "Alerts", "notifications")]
        case "macos": [("rectangle.3.group", "Windows", "mission_control"), ("square.grid.3x3", "Apps", "app_drawer"), ("menubar.dock.rectangle", "Desktop", "show_desktop"), ("magnifyingglass", "Search", "spotlight")]
        default: [("rectangle.3.group", tr("Windows"), "mission_control"), ("square.grid.3x3", tr("Start"), "app_drawer"), ("menubar.dock.rectangle", tr("Desktop"), "show_desktop"), ("magnifyingglass", tr("Search"), "spotlight")]
        }
    }

    var body: some View {
        HStack(spacing: 8) {
            ForEach(items, id: \.2) { symbol, title, action in
                Button { input.action(action) } label: {
                    VStack(spacing: 5) {
                        Image(systemName: symbol).font(.system(size: 17, weight: .medium))
                        Text(title).font(.system(size: 11, weight: .medium))
                    }
                    .foregroundStyle(Ink.text).frame(maxWidth: .infinity, minHeight: 56)
                    .background(Ink.surface, in: RoundedRectangle(cornerRadius: 15, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
    }
}

/// The keys an iPhone's keyboard doesn't have, above it while typing.
private struct KeyRow: View {
    let input: RemoteInput
    let mods: StickyMods
    let platform: String

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                key("esc") { press(KeyTable.esc) }
                key("tab") { press(KeyTable.tab) }
                mod("shift", KeyTable.Mod.shift, "Shift")
                mod("control", KeyTable.Mod.ctrl, "Control")
                mod(platform == "macos" ? "option" : "alt", KeyTable.Mod.alt, platform == "macos" ? "Option" : "Alt")
                mod(platform == "macos" ? "command" : "win", KeyTable.Mod.gui, platform == "macos" ? "Command" : "Windows")
                arrow("arrow.left", tr("Left"), KeyTable.left); arrow("arrow.down", "Down", KeyTable.down)
                arrow("arrow.up", "Up", KeyTable.up); arrow("arrow.right", tr("Right"), KeyTable.right)
                key("del") { press(KeyTable.forwardDelete) }
                key("home") { press(KeyTable.home) }
                key("end") { press(KeyTable.end) }
                key("pg up") { press(KeyTable.pageUp) }
                key("pg dn") { press(KeyTable.pageDown) }
                ForEach(1...12, id: \.self) { n in key("F\(n)") { press(0x39 + n) } }
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
        }
        .scrollIndicators(.hidden)
        .background(Ink.surface)
    }

    private func press(_ hid: Int) { input.press(hid, mods: mods.bits); mods.used() }

    private func key(_ t: String, _ a: @escaping () -> Void) -> some View {
        Button(action: a) { cap(Text(t), on: false) }
    }

    private func arrow(_ s: String, _ label: String, _ hid: Int) -> some View {
        Button { press(hid) } label: { cap(Image(systemName: s), on: false) }.buttonRepeatBehavior(.enabled).accessibilityLabel(label)
    }

    private func mod(_ t: String, _ bit: Int, _ label: String) -> some View {
        Button { mods.tap(bit) } label: {
            cap(Group { if ["shift", "control", "option", "command"].contains(t) { Image(systemName: t) } else { Text(t) } }, on: mods.bits & bit != 0)
                .overlay(alignment: .bottom) { if mods.locked & bit != 0 { Capsule().fill(Ink.onPill).frame(width: 14, height: 2).padding(.bottom, 4) } }
        }
        .accessibilityLabel(label)
        .accessibilityValue(mods.locked & bit != 0 ? tr("Locked") : mods.bits & bit != 0 ? tr("On") : tr("Off"))
    }

    private func cap(_ v: some View, on: Bool) -> some View {
        v.font(.system(size: 14, weight: .medium)).foregroundStyle(on ? Ink.onPill : Ink.text)
            .frame(minWidth: 42, minHeight: 38).padding(.horizontal, 4)
            .background(on ? Ink.pill : Ink.raised, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
    }
}

/// A clicker: next is most of the screen, so it works without looking.
private struct SlidesPad: View {
    let input: RemoteInput
    let platform: String
    @State private var since: Date?

    var body: some View {
        VStack(spacing: 12) {
            HStack {
                if let since { Text(since, style: .timer).font(.system(size: 30, weight: .semibold)).monospacedDigit().foregroundStyle(Ink.text) }
                else { Text(tr("Open your slides, then press Start")).font(.system(size: 14)).foregroundStyle(Ink.secondary) }
                Spacer()
                Button(since == nil ? tr("Start") : tr("End")) { since == nil ? start() : stop() }
                    .font(.system(size: 15, weight: .semibold)).foregroundStyle(since == nil ? Ink.onPill : Ink.text)
                    .padding(.horizontal, 20).frame(height: 42)
                    .background(since == nil ? Ink.pill : Ink.raised, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
            }
            pad("chevron.right", tr("Next"), big: true) { input.press(KeyTable.right) }
            pad("chevron.left", tr("Previous"), big: false) { input.press(KeyTable.left) }.frame(height: 110)
        }
        .padding(.horizontal, 14).padding(.bottom, 12)
    }

    private func start() {
        since = Date()
        // Keynote: Option-Command-P. PowerPoint, Impress and Google Slides elsewhere: F5.
        if platform == "macos" { input.press(0x13, mods: KeyTable.Mod.alt | KeyTable.Mod.gui) } else { input.press(KeyTable.f5) }
    }

    private func stop() { since = nil; input.press(KeyTable.esc) }

    private func pad(_ symbol: String, _ title: String, big: Bool, _ a: @escaping () -> Void) -> some View {
        Button { UIImpactFeedbackGenerator(style: .medium).impactOccurred(); a() } label: {
            VStack(spacing: 10) {
                Image(systemName: symbol).font(.system(size: big ? 54 : 28, weight: .light))
                Text(title).font(.system(size: big ? 18 : 14, weight: .medium)).foregroundStyle(Ink.secondary)
            }
            .foregroundStyle(Ink.text).frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Ink.surface, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(Ink.hairline, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }
}

private struct MediaPad: View {
    let input: RemoteInput
    let platform: String

    var body: some View {
        VStack(spacing: 14) {
            Spacer(minLength: 0)
            HStack(spacing: 26) {
                round("backward.fill", tr("Previous"), 66) { input.action("media_prev") }
                round("playpause.fill", tr("Play or pause"), 100, filled: true) { input.action("media_play_pause") }
                round("forward.fill", tr("Next"), 66) { input.action("media_next") }
            }
            .padding(.bottom, 24)
            row(tr("Volume"), "speaker.minus.fill", "speaker.plus.fill", "vol_down", "vol_up") {
                Button { input.action("vol_mute") } label: { Image(systemName: "speaker.slash.fill").foregroundStyle(Ink.text).frame(width: 52, height: 52) }.accessibilityLabel(tr("Mute"))
            }
            row(tr("Brightness"), "sun.min.fill", "sun.max.fill", "brightness_down", "brightness_up") { EmptyView() }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 18).padding(.bottom, 16)
        .frame(maxWidth: 520)
    }

    private func round(_ s: String, _ label: String, _ size: CGFloat, filled: Bool = false, _ a: @escaping () -> Void) -> some View {
        Button { UIImpactFeedbackGenerator(style: .light).impactOccurred(); a() } label: {
            Image(systemName: s).font(.system(size: size * 0.34)).foregroundStyle(filled ? Ink.onPill : Ink.text)
                .frame(width: size, height: size).background(filled ? Ink.pill : Ink.surface, in: Circle())
        }
        .accessibilityLabel(label)
    }

    private func row<M: View>(_ title: String, _ less: String, _ more: String, _ down: String, _ up: String, @ViewBuilder _ extra: () -> M) -> some View {
        HStack(spacing: 4) {
            Text(title).font(.system(size: 16, weight: .medium)).foregroundStyle(Ink.text)
            Spacer()
            extra()
            Button { input.action(down) } label: { Image(systemName: less).foregroundStyle(Ink.text).frame(width: 52, height: 52) }
                .buttonRepeatBehavior(.enabled).accessibilityLabel(tr("{0} down", title))
            Button { input.action(up) } label: { Image(systemName: more).foregroundStyle(Ink.text).frame(width: 52, height: 52) }
                .buttonRepeatBehavior(.enabled).accessibilityLabel(tr("{0} up", title))
        }
        .padding(.leading, 18).padding(.trailing, 6).padding(.vertical, 5)
        .background(Ink.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }
}
