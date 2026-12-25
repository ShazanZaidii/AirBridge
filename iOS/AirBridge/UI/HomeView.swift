import SwiftUI
import PhotosUI
import UniformTypeIdentifiers

struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var pairing = false
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var pickingPhotos = false
    @State private var importing = false
    @State private var chooseTarget: StagedSend?
    /// A device picked from a row's menu: the next pick goes there.
    @State private var fixedTarget: String?
    @State private var remote: RemoteTarget?
    @State private var unlock = FaceUnlock.shared
    @State private var airWeb = UserDefaults.standard.bool(forKey: "AirBridgeAirWeb") // test hook: -AirBridgeAirWeb YES
    @State private var web = AirWebSession.shared

    private var connected: [PeerInfo] { model.readyPeers }
    private var fileTargets: [PeerInfo] { connected.filter { $0.caps.contains("xfer") } }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    header
                    quickActions
                    devicesSection
                    airWebLink
                    if !model.devices.isEmpty { screenTimeLink }
                    if !model.hosts.isEmpty { nearbySection }
                    Button { pairing = true } label: { Label(tr("Add a device"), systemImage: "plus") }
                        .buttonStyle(PillButtonStyle(filled: model.devices.isEmpty))
                }
                .padding(.horizontal, 18)
                .padding(.bottom, 30)
            }
            .scrollIndicators(.hidden)
            .background(PageBackground())
            .navigationTitle("AirBridge")
            .toolbarTitleDisplayMode(.inlineLarge)
            .navigationDestination(isPresented: Binding(get: { model.openScreenTime }, set: { model.openScreenTime = $0 })) { ScreenTimeView() }
        }
        .sheet(isPresented: $airWeb) { AirWebView() }
        .sheet(isPresented: $pairing) { PairSheet().presentationBackground(.ultraThinMaterial) }
        .fullScreenCover(item: $remote) { r in RemoteView(peer: r.peer, mode: r.mode).environment(\.layoutDirection, .leftToRight) } // a trackpad and keys: never mirrored
        .onChange(of: model.openRemote) { _, _ in serveRemote() }
        .onChange(of: model.readyPeers) { _, _ in serveRemote() }
        .onAppear { serveRemote() }
        #if DEBUG
        // Test hook: `-AirBridgeRemote <trackpad|screen|slides|media>` opens it for the first computer that connects.
        .onChange(of: model.readyPeers) { _, list in
            if remote == nil, let m = UserDefaults.standard.string(forKey: "AirBridgeRemote"), let p = list.first(where: \.isComputer) {
                remote = RemoteTarget(peer: p, mode: RemoteView.Mode(rawValue: m))
            }
        }
        #endif
        .photosPicker(isPresented: $pickingPhotos, selection: $photoItems, maxSelectionCount: 50, matching: nil)
        .onChange(of: photoItems) { _, items in
            guard !items.isEmpty else { return }
            photoItems = []
            Task { await stagePhotos(items) }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            guard case .success(let urls) = result, !urls.isEmpty else { return }
            let staged = Outbox.stage(urls)
            route(StagedSend(files: staged.files, cleanup: staged.cleanup))
        }
        .confirmationDialog(tr("Send to"), isPresented: Binding(get: { chooseTarget != nil }, set: { if !$0 { chooseTarget?.cleanup(); chooseTarget = nil } }),
                            titleVisibility: .visible) {
            ForEach(fileTargets) { p in
                Button(p.name) { if let s = chooseTarget { send(s, to: [p.id]) }; chooseTarget = nil }
            }
            if fileTargets.count > 1 {
                Button(tr("All {0} devices", fileTargets.count)) { if let s = chooseTarget { send(s, to: fileTargets.map(\.id)) }; chooseTarget = nil }
            }
        }
    }

    /// The trackpad was asked for from outside (Control Center, a widget): open it once that device is connected.
    private func serveRemote() {
        guard let want = model.openRemote, remote == nil else { return }
        let p: PeerInfo? = switch want {
        case .first: connected.first { $0.isComputer && $0.takesInput }
        case .device(let id): connected.first { $0.id == id }
        }
        guard let p else { return }
        model.openRemote = nil
        remote = RemoteTarget(peer: p, mode: nil)
    }

    // MARK: Sections

    private var header: some View {
        Card {
            HStack(spacing: 14) {
                Image(systemName: UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone").font(.system(size: 26, weight: .light)).foregroundStyle(Ink.text)
                VStack(alignment: .leading, spacing: 3) {
                    Text(model.deviceName).font(.system(size: 17, weight: .semibold)).foregroundStyle(Ink.text)
                    Text(statusLine).font(.system(size: 13)).foregroundStyle(Ink.secondary)
                }
                Spacer()
                Circle().fill(connected.isEmpty ? Ink.tertiary : Ink.live).frame(width: 9, height: 9)
            }
        }
        .padding(.top, 6)
    }

    private var statusLine: String {
        switch connected.count {
        case 0: model.devices.isEmpty ? tr("Not paired with anything yet") : tr("Looking for your devices…")
        case 1: tr("Connected to {0}", connected[0].name)
        default: tr("Connected to {0} devices", connected.count)
        }
    }

    private var quickActions: some View {
        HStack(spacing: 10) {
            Button { ClipboardSync.shared.sendCurrent(manual: true) } label: { TileLabel(title: tr("Clipboard"), symbol: "doc.on.clipboard") }
            Button { fixedTarget = nil; pickingPhotos = true } label: { TileLabel(title: tr("Photos"), symbol: "photo.on.rectangle") }
            Button { fixedTarget = nil; importing = true } label: { TileLabel(title: tr("Files"), symbol: "doc") }
        }
        .buttonStyle(.plain)
        .disabled(connected.isEmpty)
        .opacity(connected.isEmpty ? 0.45 : 1)
    }

    private var devicesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Eyebrow(text: tr("My devices"))
            if model.devices.isEmpty {
                Card {
                    Text(tr("Open AirBridge on your computer or Android phone. Scan its pairing code, or pick it from the devices nearby."))
                        .font(.system(size: 14)).foregroundStyle(Ink.secondary)
                }
            }
            ForEach(model.devices) { d in deviceRow(d) }
        }
    }

    /// Works without any paired device: the other side only needs a browser.
    private var airWebLink: some View {
        Button { airWeb = true } label: {
            Card(padding: 14) {
                HStack(spacing: 14) {
                    Image(systemName: "qrcode").font(.system(size: 20, weight: .light)).foregroundStyle(Ink.text).frame(width: 34)
                    VStack(alignment: .leading, spacing: 3) {
                        Text("AirWeb").font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
                        Text(!web.running ? tr("Swap files with any browser on this Wi-Fi") : web.peers.isEmpty ? tr("On, nobody connected yet") : web.peers.count == 1 ? tr("On, 1 device connected") : tr("On, {0} devices connected", web.peers.count))
                            .font(.system(size: 13)).foregroundStyle(Ink.secondary)
                    }
                    Spacer()
                    Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(Ink.tertiary)
                }
            }
        }
        .buttonStyle(.plain)
    }

    private var screenTimeLink: some View {
        NavigationLink { ScreenTimeView() } label: {
            Card(padding: 14) {
                HStack(spacing: 14) {
                    Image(systemName: "hourglass").font(.system(size: 20, weight: .light)).foregroundStyle(Ink.text).frame(width: 34)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(tr("Screen time")).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
                        let today = ScreenTimeStore.shared.total(nil, day: ScreenTimeStore.dayKey())
                        Text(today > 0 ? tr("{0} today on your other devices", ScreenTimeStore.text(today)) : tr("Your other devices, day by day"))
                            .font(.system(size: 13)).foregroundStyle(Ink.secondary)
                    }
                    Spacer()
                    Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(Ink.tertiary)
                }
            }
        }
        .buttonStyle(.plain)
    }

    private func peer(_ id: String) -> PeerInfo? { connected.first { $0.id == id } }

    @ViewBuilder private func deviceRow(_ d: DeviceRow) -> some View {
        let p = peer(d.id)
        Card(padding: 14) {
          VStack(spacing: 12) {
            HStack(spacing: 14) {
                Image(systemName: Platform.symbol(d.plat, id: d.id)).font(.system(size: 22, weight: .light)).foregroundStyle(d.connected ? Ink.text : Ink.tertiary)
                    .frame(width: 34)
                VStack(alignment: .leading, spacing: 3) {
                    Text(d.name).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text).lineLimit(1)
                    HStack(spacing: 6) {
                        Text(model.sharingScreenTo == d.id ? tr("Showing this screen") : d.connected ? tr("Connected") : (d.status ?? tr("Not connected")))
                        if let b = model.batteries[d.id] {
                            Text("·")
                            Image(systemName: b.symbol)
                            Text("\(b.pct)%")
                        }
                    }
                    .font(.system(size: 13)).foregroundStyle(Ink.secondary).lineLimit(1)
                }
                Spacer()
                Menu {
                    if d.connected {
                        Button { fixedTarget = d.id; pickingPhotos = true } label: { Label(tr("Send photos"), systemImage: "photo.on.rectangle") }
                        Button { fixedTarget = d.id; importing = true } label: { Label(tr("Send files"), systemImage: "doc") }
                        Button { ClipboardSync.shared.sendCurrent(manual: true, to: d.id) } label: { Label(tr("Send clipboard"), systemImage: "doc.on.clipboard") }
                        if p?.isComputer == true {
                            Button { ScreenShare.prepare(d.id) } label: { Label(tr("Show this screen there"), systemImage: "rectangle.on.rectangle") }
                        }
                        Button { PeerManager.shared.disconnect(peerId: d.id) } label: { Label(tr("Disconnect"), systemImage: "bolt.horizontal") }
                    } else {
                        Button { PeerManager.shared.connect(peerId: d.id) } label: { Label(tr("Connect"), systemImage: "bolt.horizontal.fill") }
                    }
                    Button {
                        PeerStore.shared.setClipboardOff(!d.clipboardOff, for: d.id)
                        PeerManager.shared.refreshUI()
                    } label: {
                        if !d.clipboardOff {
                            Label(tr("Sync Clipboard"), systemImage: "checkmark")
                        } else {
                            Text(tr("Sync Clipboard"))
                        }
                    }
                    Button(role: .destructive) { PeerManager.shared.forget(peerId: d.id) } label: { Label(tr("Forget"), systemImage: "trash") }
                } label: {
                    Image(systemName: "ellipsis").font(.system(size: 17, weight: .semibold)).foregroundStyle(Ink.secondary)
                        .frame(width: 36, height: 36).contentShape(Rectangle())
                }
            }
            if let p, p.takesInput || p.showsScreen || unlock.canOffer(d.id) {
                HStack(spacing: 8) {
                    if p.takesInput { rowButton(tr("Trackpad"), "rectangle.and.hand.point.up.left") { remote = RemoteTarget(peer: p, mode: .trackpad) } }
                    if p.showsScreen { rowButton(tr("Screen"), "display") { remote = RemoteTarget(peer: p, mode: .screen) } }
                    if unlock.canOffer(d.id) { rowButton(tr("Unlock"), "faceid") { unlock.unlock(d.id, name: d.name) }.disabled(unlock.busy.contains(d.id)) }
                }
            }
          }
        }
    }

    private func rowButton(_ title: String, _ symbol: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: symbol).font(.system(size: 14, weight: .medium)).foregroundStyle(Ink.text).lineLimit(1)
                .frame(maxWidth: .infinity, minHeight: 42)
                .background(Ink.raised, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    private var nearbySection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Eyebrow(text: tr("Nearby"))
            ForEach(model.hosts) { h in
                Button { PeerManager.shared.pairConfirm(hostId: h.id) } label: {
                    Card(padding: 14) {
                        HStack(spacing: 14) {
                            Image(systemName: Platform.symbol(h.plat, id: h.id)).font(.system(size: 22, weight: .light)).foregroundStyle(Ink.secondary).frame(width: 34)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(h.name).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
                                Text(h.status ?? tr("Tap to pair")).font(.system(size: 13)).foregroundStyle(Ink.secondary)
                            }
                            Spacer()
                            Image(systemName: "plus.circle").foregroundStyle(Ink.secondary)
                        }
                    }
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: Sending

    private func stagePhotos(_ items: [PhotosPickerItem]) async {
        var files: [URL] = []
        for item in items {
            if let f = try? await item.loadTransferable(type: PickedFile.self) { files.append(f.url) }
        }
        guard !files.isEmpty else { model.notice(tr("Couldn't read those photos")); return }
        route(StagedSend(files: files, cleanup: { for f in files { Outbox.discard(f) } }))
    }

    private func route(_ s: StagedSend) {
        if let id = fixedTarget { fixedTarget = nil; send(s, to: [id]); return }
        switch fileTargets.count {
        case 0: s.cleanup(); model.notice(tr("No device is connected"))
        case 1: send(s, to: [fileTargets[0].id])
        default: chooseTarget = s
        }
    }

    private func send(_ s: StagedSend, to ids: [String]) {
        let left = CountDown(ids.count, then: s.cleanup)
        for id in ids { PeerManager.shared.sendFiles(s.files, to: id, cleanup: { left.one() }) }
    }
}

struct RemoteTarget: Identifiable {
    let peer: PeerInfo
    let mode: RemoteView.Mode?
    var id: String { peer.id }
}

/// Files picked and copied into the outbox, waiting for a target.
struct StagedSend {
    let files: [URL]
    let cleanup: () -> Void
}

/// A photo or video from the photo picker, copied into the outbox under its own name.
struct PickedFile: Transferable {
    let url: URL
    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .item) { received in
            let staged = Outbox.stage([received.file])
            guard let url = staged.files.first else { throw CocoaError(.fileReadUnknown) }
            return PickedFile(url: url)
        }
    }
}
