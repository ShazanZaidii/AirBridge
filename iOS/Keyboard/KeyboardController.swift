import SwiftUI
import UIKit

/// The AirBridge keyboard: not a replacement for yours, a strip you switch to for a moment. It shows what your other
/// devices copied, ready to insert into any app, and sends this iPhone's clipboard. It never sees what you type on
/// other keyboards, and has no keys that send anything but the clipboard.
final class KeyboardController: UIInputViewController {
    private let state = KeyboardState()

    override func viewDidLoad() {
        super.viewDidLoad()
        state.insert = { [weak self] in self?.textDocumentProxy.insertText($0) }
        state.delete = { [weak self] in self?.textDocumentProxy.deleteBackward() }
        let host = UIHostingController(rootView: KeyboardView(state: state, globe: { [weak self] in AnyView(GlobeKey(controller: self)) }))
        addChild(host)
        host.view.backgroundColor = .clear
        host.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor), host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: view.topAnchor), host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        let h = view.heightAnchor.constraint(equalToConstant: 250)
        h.priority = .init(999)
        h.isActive = true
        host.didMove(toParent: self)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        state.needsGlobe = needsInputModeSwitchKey
        state.start(fullAccess: hasFullAccess)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        state.stop()
    }
}

/// The system's own next-keyboard behaviour (tap switches, hold lists keyboards).
private struct GlobeKey: UIViewRepresentable {
    weak var controller: UIInputViewController?
    func makeUIView(context: Context) -> UIButton {
        let b = UIButton(type: .system)
        b.setImage(UIImage(systemName: "globe"), for: .normal)
        b.tintColor = .label
        b.accessibilityLabel = tr("Next keyboard")
        if let controller { b.addTarget(controller, action: #selector(UIInputViewController.handleInputModeList(from:with:)), for: .allTouchEvents) }
        return b
    }
    func updateUIView(_ v: UIButton, context: Context) {}
}

@MainActor @Observable final class KeyboardState {
    var glance = Glance()
    var fullAccess = false
    var needsGlobe = true
    var status: String?
    var insert: (String) -> Void = { _ in }
    var delete: () -> Void = {}
    private var started = false
    private var running = false
    private var shown = false

    var connected: [PeerInfo] { AppModel.shared.readyPeers }

    func start(fullAccess: Bool) {
        self.fullAccess = fullAccess
        guard fullAccess else { return }
        PeerStore.shared.reload()
        glance = Glance.load()
        shown = true
        connect()
    }

    private func connect() {
        guard shown, !running, !glance.devices.isEmpty else { return }
        // Inside AirBridge itself the app holds the connection; a second one would push it out. Look again in a moment:
        // the user may just have left it.
        guard !Glance.appIsActive else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in self?.connect() }
            return
        }
        running = true
        defer { for d in glance.devices { PeerManager.shared.connect(peerId: d.id) } }
        guard !started else { return }
        started = true
        Proto.caps = ["clip"]
        ClipboardSync.onText = { text, peer in onMain { self.received(text, from: peer) } }
        SessionHooks.peers = { list in
            // Ask for what is on their clipboard now: it was probably copied before this keyboard opened (§5).
            for p in list where !PeerStore.shared.isClipboardOff(p.id) {
                PeerManager.shared.send(to: p.id, ["t": "clip_request"])
            }
        }
        PeerManager.shared.start(autoConnect: false)
    }

    func stop() {
        shown = false
        guard running else { return }
        running = false
        // iOS keeps this process for the next time: leave the devices to the app until then.
        for d in glance.devices { PeerManager.shared.disconnect(peerId: d.id) }
    }

    private func received(_ text: String, from peer: String) {
        var g = Glance.load()
        g.add(text, from: g.devices.first { $0.id == peer }?.name ?? tr("another device"))
        g.save()
        glance = g
    }

    func sendClipboard() {
        guard let text = UIPasteboard.general.string ?? UIPasteboard.general.url?.absoluteString, !text.isEmpty else { status = tr("Nothing to send"); return }
        let to = connected.filter { $0.caps.contains("clip") && !PeerStore.shared.isClipboardOff($0.id) }
        guard !to.isEmpty else { status = Glance.appIsActive ? tr("Send it from AirBridge") : tr("No device is connected"); return }
        PeerManager.shared.broadcastClip(["t": "clip", "kind": "text", "text": String(text.prefix(Proto.clipMaxBytes / 4)), "ts": Proto.nowMs()])
        status = to.count == 1 ? tr("Sent to {0}", to[0].name) : tr("Sent to {0} devices", to.count)
    }
}

struct KeyboardView: View {
    @Bindable var state: KeyboardState
    let globe: () -> AnyView
    /// What the system keyboard's keys look like: white on light, a lifted grey on dark.
    private static let keyFill = Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 1, alpha: 0.16) : .white })

    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                Text(line).font(.system(size: 13)).foregroundStyle(Color.secondary).lineLimit(1)
                Spacer()
                Button { state.sendClipboard() } label: {
                    Label(tr("Send clipboard"), systemImage: "arrow.up.doc.on.clipboard").font(.system(size: 14, weight: .semibold)).foregroundStyle(Color(uiColor: .systemBackground))
                        .padding(.horizontal, 13).frame(height: 36).background(Color.primary, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                }
                .disabled(!state.fullAccess).opacity(state.fullAccess ? 1 : 0.4)
            }
            content
            HStack(spacing: 6) {
                if state.needsGlobe { globe().frame(width: 50, height: 42).background(Self.keyFill, in: RoundedRectangle(cornerRadius: 9, style: .continuous)) }
                key { Text(tr("space")).font(.system(size: 15)) } action: { state.insert(" ") }.frame(maxWidth: .infinity)
                key { Image(systemName: "return") } action: { state.insert("\n") }.frame(width: 66).accessibilityLabel(tr("Return"))
                key { Image(systemName: "delete.left") } action: { state.delete() }.frame(width: 50).buttonRepeatBehavior(.enabled).accessibilityLabel(tr("Delete"))
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 9)
    }

    private var line: String {
        if let s = state.status { return s }
        if !state.fullAccess { return "AirBridge" }
        switch state.connected.count {
        case 0: return Glance.appIsActive ? "AirBridge" : tr("Looking for your devices…")
        case 1: return state.connected[0].name
        default: return tr("{0} devices", state.connected.count)
        }
    }

    @ViewBuilder private var content: some View {
        if !state.fullAccess {
            message(tr("Turn on Allow Full Access to show what your devices copied"), tr("Settings › General › Keyboard › Keyboards › AirBridge. This keyboard only ever sends your clipboard, when you press Send."))
        } else if state.glance.clips.isEmpty {
            message(tr("Nothing copied yet"), tr("Text you copy on your other devices shows here, ready to insert."))
        } else {
            ScrollView(.horizontal) {
                HStack(spacing: 8) {
                    ForEach(state.glance.clips, id: \.self) { c in
                        Button { state.insert(c.text) } label: {
                            VStack(alignment: .leading, spacing: 6) {
                                Text(c.text).font(.system(size: 14)).foregroundStyle(Color.primary).lineLimit(5).multilineTextAlignment(.leading)
                                Spacer(minLength: 0)
                                Text(c.from).font(.system(size: 11)).foregroundStyle(Color.secondary).lineLimit(1)
                            }
                            .padding(11).frame(width: 168, alignment: .leading).frame(maxHeight: .infinity)
                            .background(Self.keyFill, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint(tr("Inserts it"))
                    }
                }
            }
            .scrollIndicators(.hidden)
        }
    }

    private func message(_ t: String, _ s: String) -> some View {
        VStack(spacing: 5) {
            Text(t).font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.primary)
            Text(s).font(.system(size: 12)).foregroundStyle(Color.secondary)
        }
        .multilineTextAlignment(.center).padding(.horizontal, 16).frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func key<L: View>(@ViewBuilder _ l: () -> L, action: @escaping () -> Void) -> some View {
        Button(action: action) { l().foregroundStyle(Color.primary).frame(maxWidth: .infinity, minHeight: 42).background(Self.keyFill, in: RoundedRectangle(cornerRadius: 9, style: .continuous)) }
    }
}
