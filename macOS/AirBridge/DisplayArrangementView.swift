import SwiftUI
import Combine
import CoreGraphics

/// Ready peers, mirrored on the main thread for SwiftUI.
final class PeerDirectory: ObservableObject {
    static let shared = PeerDirectory()
    @Published var peers: [PeerInfo] = []
}

/// Design tokens: neutral graphite + one blue accent, matching the phone app.
private enum Tok {
    static func hex(_ v: UInt32) -> Color {
        Color(.sRGB, red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255,
              blue: Double(v & 0xFF) / 255, opacity: 1)
    }
    static let background = hex(0x0F0F11)
    static let card = hex(0x1B1B1E)
    static let muted = hex(0x27272B)
    static let mutedFg = hex(0xA1A1A8)
    static let fg = hex(0xF4F4F6)
    static let primary = hex(0x242428)
    static let secondary = hex(0x34343A)
    static let border = hex(0x4A4A50)
    static let accent = hex(0x5B9DFF)
    static let onAccent = hex(0x0F0F11)
    static let destructive = hex(0xE5484D)

    static let xs: CGFloat = 4, sm: CGFloat = 8, md: CGFloat = 16, lg: CGFloat = 24
    static let radius: CGFloat = 8, cardRadius: CGFloat = 12
    static let transition = Animation.easeOut(duration: 0.2)
}

/// Lets the user place each controllable peer on an outer edge of the real display layout, shows which
/// peer each edge leads to (§8.6), the lease state of this Mac, and the push-through settings (§8.2).
struct DisplayArrangementView: View {
    private let previewGeo: DisplayGeometry?
    @ObservedObject private var directory = PeerDirectory.shared
    @State private var geo: DisplayGeometry
    @State private var placements = Layout.shared.all()
    @State private var dragOffsets: [String: CGSize] = [:]
    @State private var hovered: String?
    @State private var status = ControlStatus.shared.snapshot
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(previewGeo: DisplayGeometry? = nil) {
        self.previewGeo = previewGeo
        _geo = State(initialValue: previewGeo ?? DisplayGeometry.current())
    }

    @AppStorage(CaptureSettings.thresholdKey) private var threshold: Double = 100
    @AppStorage(CaptureSettings.requireOptionKey) private var requireOption = false
    @AppStorage(CaptureSettings.edgeColorKey) private var edgeColorHex = CaptureSettings.defaultEdgeColorHex
    @AppStorage(CaptureSettings.edgeKey(.left)) private var leftOn = true
    @AppStorage(CaptureSettings.edgeKey(.right)) private var rightOn = true
    @AppStorage(CaptureSettings.edgeKey(.top)) private var topOn = true
    @AppStorage(CaptureSettings.edgeKey(.bottom)) private var bottomOn = true

    private let canvas = CGSize(width: 640, height: 360)
    private let margin: CGFloat = 64
    private let thickness: CGFloat = 34
    private let gap: CGFloat = 6
    private let trayHeight: CGFloat = 60

    /// A device that can sit on an edge: online controllable peers plus offline ones that still hold an edge.
    private struct Item: Identifiable, Equatable {
        let id: String
        let name: String
        let online: Bool
        var platform = ""

        var symbol: String {
            guard online else { return "wifi.slash" }
            if DeviceForm.isTV(id) { return "tv" }
            switch platform {
            case "android", "ios": return "iphone"
            case "macos": return "laptopcomputer"
            case "windows", "linux": return "desktopcomputer"
            default: return "display"
            }
        }
    }

    private var items: [Item] {
        let online = directory.peers.filter { $0.caps.contains("ctl_target") }
        var list = online.map { Item(id: $0.id, name: $0.name, online: true, platform: $0.platform) }
        let ids = Set(list.map(\.id))
        for (id, p) in placements where p.edge != nil && !ids.contains(id) && PeerStore.shared.hasKey(id) {
            list.append(Item(id: id, name: p.name.isEmpty ? tr("Device") : p.name, online: false))
        }
        return list.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Tok.md) {
            header
            canvasCard
            HStack(alignment: .top, spacing: Tok.md) {
                edgesCard
                VStack(spacing: Tok.md) {
                    crossingCard
                    thisMacCard
                }
                .frame(width: 270)
            }
        }
        .padding(Tok.lg)
        .frame(width: canvas.width + 2 * Tok.lg)
        .background(Tok.background)
        .foregroundStyle(Tok.fg)
        .tint(Tok.accent)
        .preferredColorScheme(.dark)
        .onAppear {
            geo = previewGeo ?? DisplayGeometry.current()
            placements = Layout.shared.all()
            status = ControlStatus.shared.snapshot
            if directory.peers.isEmpty { directory.peers = PeerBus.shared.peers() }
        }
        .onReceive(NotificationCenter.default.publisher(for: Layout.changed)) { _ in
            placements = Layout.shared.all()
        }
        .onReceive(NotificationCenter.default.publisher(for: ControlStatus.notification)) { _ in
            status = ControlStatus.shared.snapshot
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)) { _ in
            geo = previewGeo ?? DisplayGeometry.current()
        }
    }

    // MARK: header

    private var header: some View {
        HStack(alignment: .center, spacing: Tok.md) {
            Image(systemName: "rectangle.on.rectangle")
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(Tok.accent)
                .frame(width: 40, height: 40)
                .background(RoundedRectangle(cornerRadius: Tok.radius).fill(Tok.primary))
            VStack(alignment: .leading, spacing: 2) {
                Text(tr("Arrange Devices")).font(.title3.weight(.semibold))
                Text(tr("Drag a device to the edge that leads to it. Push the pointer firmly through that edge to cross."))
                    .font(.callout)
                    .foregroundStyle(Tok.mutedFg)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
    }

    private func card<Content: View>(_ title: String, _ symbol: String, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: Tok.sm + 4) {
            Label(title, systemImage: symbol)
                .font(.headline)
            content()
        }
        .padding(Tok.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: Tok.cardRadius)
                .fill(Tok.card)
                .overlay(RoundedRectangle(cornerRadius: Tok.cardRadius).stroke(Color.white.opacity(0.08), lineWidth: 1))
                .shadow(color: .black.opacity(0.1), radius: 3, y: 2)
        )
    }

    // MARK: canvas

    private var canvasCard: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: Tok.cardRadius)
                .fill(Tok.card)
                .overlay(RoundedRectangle(cornerRadius: Tok.cardRadius).stroke(Color.white.opacity(0.08), lineWidth: 1))
            ForEach(Array(geo.rects.enumerated()), id: \.offset) { _, r in
                displayTile(r)
            }
            ForEach(ScreenEdge.allCases, id: \.self) { edge in
                edgeGlow(edge)
            }
            RoundedRectangle(cornerRadius: Tok.radius)
                .stroke(Tok.border, style: StrokeStyle(lineWidth: 1, dash: [4]))
                .frame(width: canvas.width - 2 * Tok.md, height: trayHeight - Tok.md)
                .overlay(alignment: .trailing) {
                    Label(tr("Not used"), systemImage: "tray")
                        .font(.caption)
                        .foregroundStyle(Tok.mutedFg)
                        .padding(.trailing, Tok.sm + 2)
                }
                .position(x: canvas.width / 2, y: canvas.height + trayHeight / 2 - Tok.xs)
            ForEach(items) { item in
                peerTile(item)
            }
            if items.isEmpty {
                Label(tr("No connected device can be controlled right now."), systemImage: "antenna.radiowaves.left.and.right.slash")
                    .font(.callout)
                    .foregroundStyle(Tok.mutedFg)
                    .position(x: canvas.width / 2, y: canvas.height + trayHeight / 2 - Tok.xs)
            }
        }
        .frame(width: canvas.width, height: canvas.height + trayHeight)
        .coordinateSpace(name: "canvas")
    }

    private var scale: CGFloat {
        min((canvas.width - 2 * margin) / max(1, geo.union.width),
            (canvas.height - 2 * margin) / max(1, geo.union.height))
    }

    private func toView(_ r: CGRect) -> CGRect {
        let s = scale
        let ox = (canvas.width - geo.union.width * s) / 2 - geo.union.minX * s
        let oy = (canvas.height - geo.union.height * s) / 2 - geo.union.minY * s
        return CGRect(x: ox + r.minX * s, y: oy + r.minY * s, width: r.width * s, height: r.height * s)
    }

    private var desktop: CGRect { toView(geo.union) }

    private func tileRect(_ item: Item) -> CGRect {
        let bb = desktop
        guard let p = placements[item.id], let edge = p.edge else {
            let parked = items.filter { placements[$0.id]?.edge == nil }
            let i = CGFloat(parked.firstIndex(where: { $0.id == item.id }) ?? 0)
            return CGRect(x: Tok.lg + i * 122, y: canvas.height + 8, width: 114, height: 34)
        }
        let a = CGFloat(p.start), b = CGFloat(p.end)
        switch edge {
        case .left: return CGRect(x: bb.minX - gap - thickness, y: bb.minY + a * bb.height, width: thickness, height: (b - a) * bb.height)
        case .right: return CGRect(x: bb.maxX + gap, y: bb.minY + a * bb.height, width: thickness, height: (b - a) * bb.height)
        case .top: return CGRect(x: bb.minX + a * bb.width, y: bb.minY - gap - thickness, width: (b - a) * bb.width, height: thickness)
        case .bottom: return CGRect(x: bb.minX + a * bb.width, y: bb.maxY + gap, width: (b - a) * bb.width, height: thickness)
        }
    }

    private func displayTile(_ r: CGRect) -> some View {
        let v = toView(r)
        let isMain = r == geo.mainRect
        return RoundedRectangle(cornerRadius: 6)
            .fill(isMain ? Tok.secondary : Tok.primary)
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Tok.border, lineWidth: 1))
            .overlay(alignment: .top) {
                if isMain {
                    UnevenRoundedRectangle(topLeadingRadius: 6, topTrailingRadius: 6)
                        .fill(Color.white.opacity(0.18))
                        .frame(height: 5)
                }
            }
            .overlay {
                VStack(spacing: 2) {
                    Image(systemName: isMain ? "laptopcomputer" : "display").font(.system(size: 14))
                    Text(isMain ? tr("This Mac") : tr("Display")).font(.caption.weight(.semibold))
                    Text("\(Int(r.width)) × \(Int(r.height))").font(.caption2).foregroundStyle(Tok.mutedFg)
                }
            }
            .frame(width: max(1, v.width - 2), height: max(1, v.height - 2))
            .position(x: v.midX, y: v.midY)
    }

    /// Thin accent line on each edge that leads somewhere (dim when the edge is off or the peer is offline).
    @ViewBuilder
    private func edgeGlow(_ edge: ScreenEdge) -> some View {
        ForEach(assignments(edge), id: \.0) { id, p in
            let bb = desktop
            let a = CGFloat(p.start), b = CGFloat(p.end)
            let lit = isOnline(id) && edgeEnabled(edge)
            let r: CGRect = {
                switch edge {
                case .left: return CGRect(x: bb.minX - 1, y: bb.minY + a * bb.height, width: 3, height: (b - a) * bb.height)
                case .right: return CGRect(x: bb.maxX - 2, y: bb.minY + a * bb.height, width: 3, height: (b - a) * bb.height)
                case .top: return CGRect(x: bb.minX + a * bb.width, y: bb.minY - 1, width: (b - a) * bb.width, height: 3)
                case .bottom: return CGRect(x: bb.minX + a * bb.width, y: bb.maxY - 2, width: (b - a) * bb.width, height: 3)
                }
            }()
            Capsule()
                .fill(Tok.accent.opacity(lit ? 0.9 : 0.25))
                .frame(width: r.width, height: r.height)
                .position(x: r.midX, y: r.midY)
                .allowsHitTesting(false)
        }
    }

    private func peerTile(_ item: Item) -> some View {
        let r = tileRect(item)
        let off = dragOffsets[item.id] ?? .zero
        let edge = placements[item.id]?.edge
        let vertical = edge?.isVertical ?? false
        let dragging = off != .zero
        let isHover = hovered == item.id
        let leased = status.controlledBy == item.name || status.controlling == item.name
        return RoundedRectangle(cornerRadius: Tok.radius)
            .fill(item.online ? Tok.accent : Tok.muted)
            .overlay(
                RoundedRectangle(cornerRadius: Tok.radius)
                    .stroke(item.online ? Color.white.opacity(leased ? 0.9 : 0) : Tok.border,
                            style: StrokeStyle(lineWidth: leased ? 2 : 1, dash: item.online ? [] : [3]))
            )
            .overlay {
                HStack(spacing: Tok.xs) {
                    Image(systemName: item.symbol).font(.caption2)
                    Text(item.name).font(.caption.weight(.semibold)).lineLimit(1)
                }
                .foregroundStyle(item.online ? Tok.onAccent : Tok.mutedFg)
                .rotationEffect(vertical ? .degrees(-90) : .zero)
                .fixedSize()
            }
            .clipped()
            .shadow(color: .black.opacity(dragging ? 0.35 : (isHover ? 0.2 : 0)), radius: dragging ? 8 : 4, y: dragging ? 6 : 2)
            .frame(width: r.width, height: r.height)
            .position(x: r.midX + off.width, y: r.midY + off.height)
            .animation(reduceMotion || dragging ? nil : Tok.transition, value: placements)
            .animation(reduceMotion ? nil : Tok.transition, value: isHover)
            .onHover { inside in
                if inside { hovered = item.id } else if hovered == item.id { hovered = nil }
            }
            .pointerStyle(dragging ? .grabActive : .grabIdle)
            .overlay { if let edge { ends(item, edge) } }
            .gesture(
                DragGesture(coordinateSpace: .named("canvas"))
                    .onChanged { dragOffsets[item.id] = $0.translation }
                    .onEnded { v in
                        dragOffsets[item.id] = nil
                        drop(item, at: CGPoint(x: r.midX + v.translation.width, y: r.midY + v.translation.height))
                    }
            )
            .help(item.online ? tr("{0}: drag to an edge, or to the tray to stop crossing", item.name)
                              : tr("{0} is offline; its edge does nothing until it reconnects", item.name))
            .accessibilityLabel(item.name)
            .accessibilityValue(edge.map { tr("{0} edge", tr($0.rawValue)) } ?? tr("not used"))
    }

    /// The two ends of a tile: pull one to change how much of the edge leads there.
    private func ends(_ item: Item, _ edge: ScreenEdge) -> some View {
        let vertical = edge.isVertical
        return ForEach([false, true], id: \.self) { far in
            Color.clear
                .contentShape(Rectangle())
                .frame(width: vertical ? nil : 10, height: vertical ? 10 : nil)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: vertical ? (far ? .bottom : .top) : (far ? .trailing : .leading))
                .allowsHitTesting(true)
                .pointerStyle(vertical ? .rowResize : .columnResize)
                .highPriorityGesture(
                    DragGesture(minimumDistance: 1, coordinateSpace: .named("canvas")).onChanged { v in
                        guard let p = placements[item.id] else { return }
                        let bb = desktop
                        let at = Double(vertical ? (v.location.y - bb.minY) / max(1, bb.height) : (v.location.x - bb.minX) / max(1, bb.width))
                        let a = far ? p.start : min(max(0, at), p.end - 0.1), b = far ? max(min(1, at), p.start + 0.1) : p.end
                        Layout.shared.userPlaced(item.id, edge: edge, start: a, end: b, name: item.name)
                    }
                )
        }
    }

    private func drop(_ item: Item, at c: CGPoint) {
        let current = placements[item.id] ?? Placement()
        let length = max(0.1, current.end - current.start)
        if c.y > canvas.height {
            Layout.shared.userPlaced(item.id, edge: nil, start: current.start, end: current.end, name: item.name)
            return
        }
        let bb = desktop
        // Pick the side the drop point is furthest outside of (or nearest to, if inside).
        let outside: [(ScreenEdge, CGFloat)] = [
            (.left, bb.minX - c.x), (.right, c.x - bb.maxX), (.top, bb.minY - c.y), (.bottom, c.y - bb.maxY),
        ]
        let edge = outside.max { $0.1 < $1.1 }!.0
        let t = edge.isVertical ? (c.y - bb.minY) / max(1, bb.height) : (c.x - bb.minX) / max(1, bb.width)
        let start = min(max(0, Double(t) - length / 2), 1 - length)
        Layout.shared.userPlaced(item.id, edge: edge, start: start, end: start + length, name: item.name)
    }

    // MARK: edges

    private func assignments(_ edge: ScreenEdge) -> [(String, Placement)] {
        placements.filter { $0.value.edge == edge }.sorted { $0.value.start < $1.value.start }.map { ($0.key, $0.value) }
    }

    private func isOnline(_ id: String) -> Bool {
        directory.peers.contains { $0.id == id && $0.caps.contains("ctl_target") }
    }

    private func edgeEnabled(_ e: ScreenEdge) -> Bool {
        switch e {
        case .left: return leftOn
        case .right: return rightOn
        case .top: return topOn
        case .bottom: return bottomOn
        }
    }

    private func edgeBinding(_ e: ScreenEdge) -> Binding<Bool> {
        switch e {
        case .left: return $leftOn
        case .right: return $rightOn
        case .top: return $topOn
        case .bottom: return $bottomOn
        }
    }

    private static func symbol(_ e: ScreenEdge) -> String {
        switch e {
        case .left: return "arrow.left.to.line"
        case .right: return "arrow.right.to.line"
        case .top: return "arrow.up.to.line"
        case .bottom: return "arrow.down.to.line"
        }
    }

    private var edgesCard: some View {
        card(tr("Edges"), "arrow.left.and.right.square") {
            VStack(spacing: Tok.sm) {
                ForEach(ScreenEdge.allCases, id: \.self) { edge in
                    edgeRow(edge)
                    if edge != ScreenEdge.allCases.last { Divider().overlay(Color.white.opacity(0.06)) }
                }
            }
            Text(tr("Devices can share an edge: drop a second one on it, then pull a tile's end or use − and + to divide it. The part of a device that is offline does nothing."))
                .font(.caption)
                .foregroundStyle(Tok.mutedFg)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func edgeRow(_ edge: ScreenEdge) -> some View {
        let here = assignments(edge)
        let enabled = edgeEnabled(edge)
        let more = items.filter { i in i.online && !here.contains { $0.0 == i.id } }
        return VStack(alignment: .leading, spacing: Tok.xs) {
            HStack(spacing: Tok.sm) {
                Image(systemName: Self.symbol(edge))
                    .foregroundStyle(enabled && here.contains { isOnline($0.0) } ? Tok.accent : Tok.mutedFg)
                    .frame(width: 18)
                Text(tr("{0} edge", tr(edge.rawValue.capitalized))).font(.callout.weight(.medium))
                if here.isEmpty { Text(tr("Not assigned")).font(.caption).foregroundStyle(Tok.mutedFg) }
                Spacer(minLength: Tok.sm)
                if !more.isEmpty {
                    Menu {
                        ForEach(more) { item in
                            Button(item.name) { Layout.shared.userPlaced(item.id, edge: edge, start: 0.5, end: 1, name: item.name) }
                        }
                    } label: {
                        Image(systemName: "plus.circle")
                    }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .pointerStyle(.link)
                    .help(here.isEmpty ? tr("Put a device on this edge") : tr("Share this edge with another device"))
                }
                Toggle("", isOn: edgeBinding(edge))
                    .toggleStyle(.switch)
                    .controlSize(.mini)
                    .labelsHidden()
                    .help(enabled ? tr("Crossing on this edge is on") : tr("Crossing on this edge is off"))
                    .accessibilityLabel(tr("{0} edge crossing", tr(edge.rawValue.capitalized)))
            }
            ForEach(here, id: \.0) { id, p in deviceRow(id, p) }
        }
        .frame(minHeight: 30)
    }

    private static func alignTitle(_ align: EdgeAlign) -> String {
        switch align {
        case .start: return tr("Start")
        case .middle: return tr("Middle")
        case .end: return tr("End")
        }
    }

    private static func activeAlign(_ p: Placement) -> EdgeAlign? {
        let size = p.end - p.start
        guard size < 0.99 else { return nil }
        let targets: [(EdgeAlign, Double)] = [(.start, 0), (.middle, (1 - size) / 2), (.end, 1 - size)]
        let best = targets.min { abs(p.start - $0.1) < abs(p.start - $1.1) }
        guard let best, abs(p.start - best.1) <= 0.011 else { return nil }
        return best.0
    }

    /// A device on an edge, how much of the edge it has, and where along the edge it sits.
    private func deviceRow(_ id: String, _ p: Placement) -> some View {
        let online = isOnline(id), name = p.name.isEmpty ? tr("Device") : p.name
        let pct = Int(((p.end - p.start) * 100).rounded())
        let active = Self.activeAlign(p)
        return VStack(alignment: .leading, spacing: Tok.xs) {
            HStack(spacing: Tok.xs) {
                Text(name).lineLimit(1).foregroundStyle(online ? Tok.fg : Tok.mutedFg)
                if !online { Text(tr("· offline")).foregroundStyle(Tok.mutedFg) }
                Spacer(minLength: Tok.sm)
                Button { Layout.shared.resize(id, to: Double(max(10, (pct - 1) / 5 * 5)) / 100) } label: { Image(systemName: "minus").frame(width: 20, height: 18).contentShape(Rectangle()) }
                    .disabled(pct <= 10)
                    .help(tr("Less of the edge"))
                    .accessibilityLabel(tr("{0}: less of the edge", name))
                Text("\(pct)%").monospacedDigit().frame(width: 36)
                    .help(tr("How much of the edge leads to {0}", name))
                Button { Layout.shared.resize(id, to: Double(min(100, pct / 5 * 5 + 5)) / 100) } label: { Image(systemName: "plus").frame(width: 20, height: 18).contentShape(Rectangle()) }
                    .disabled(pct >= 100)
                    .help(tr("More of the edge"))
                    .accessibilityLabel(tr("{0}: more of the edge", name))
                Button { Layout.shared.userPlaced(id, edge: nil, start: p.start, end: p.end, name: p.name) } label: { Image(systemName: "xmark").frame(width: 20, height: 18).contentShape(Rectangle()) }
                    .help(tr("Take {0} off this edge", name))
                    .accessibilityLabel(tr("Take {0} off this edge", name))
            }
            HStack(spacing: 2) {
                ForEach(EdgeAlign.allCases, id: \.self) { align in
                    let isOn = active == align
                    Button { Layout.shared.align(id, to: align) } label: {
                        Text(Self.alignTitle(align))
                            .font(.caption2.weight(isOn ? .semibold : .regular))
                            .foregroundStyle(isOn ? Tok.fg : Tok.mutedFg)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(RoundedRectangle(cornerRadius: 4, style: .continuous).fill(isOn ? Tok.secondary : .clear))
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel(tr("{0}: {1}", name, Self.alignTitle(align)))
                    .accessibilityAddTraits(isOn ? .isSelected : [])
                }
            }
            .padding(2)
            .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Tok.primary))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(Color.white.opacity(0.08), lineWidth: 1))
        }
        .buttonStyle(.plain)
        .font(.caption)
        .padding(.leading, 26)
    }

    // MARK: crossing settings

    private var edgeColorBinding: Binding<Color> {
        Binding(
            get: { Color(nsColor: CaptureSettings.color(fromHex: edgeColorHex)) },
            set: { edgeColorHex = CaptureSettings.hex(NSColor($0)); previewEdge() }
        )
    }

    /// A quick flash of the glow along the main screen's right edge, so the new colour can be judged.
    private func previewEdge() {
        let r = CGDisplayBounds(CGMainDisplayID())
        let t = EdgeIndicator.thickness
        EdgeIndicator.shared.flash(rect: CGRect(x: r.maxX - t, y: r.minY + r.height * 0.3, width: t, height: r.height * 0.4))
    }

    private var strengthBinding: Binding<Int> {
        Binding(
            get: {
                CaptureStrength.allCases.min { abs(Double($0.rawValue) - threshold) < abs(Double($1.rawValue) - threshold) }!.rawValue
            },
            set: { threshold = Double($0) }
        )
    }

    private var crossingCard: some View {
        card(tr("Crossing"), "cursorarrow.motionlines") {
            VStack(alignment: .leading, spacing: Tok.xs) {
                Text(tr("Push-through")).font(.caption).foregroundStyle(Tok.mutedFg)
                Picker(tr("Push-through"), selection: strengthBinding) {
                    ForEach(CaptureStrength.allCases) { Text($0.label).tag($0.rawValue) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }
            Toggle(isOn: $requireOption) {
                Label(tr("Also hold Option to cross"), systemImage: "option")
                    .font(.callout)
            }
            .toggleStyle(.checkbox)
            HStack(spacing: Tok.sm) {
                ColorPicker(tr("Edge glow"), selection: edgeColorBinding, supportsOpacity: false)
                    .font(.callout)
                if edgeColorHex.uppercased() != CaptureSettings.defaultEdgeColorHex {
                    Button(tr("Reset")) { edgeColorHex = CaptureSettings.defaultEdgeColorHex; previewEdge() }
                        .buttonStyle(.link)
                }
            }
            Text(tr("Resting the cursor on an edge never crosses. Keep pushing outward for a moment: the bar on the edge glows and fills, then the cursor moves over. Come back the same way, or press Control-Option-Command-Esc."))
                .font(.caption)
                .foregroundStyle(Tok.mutedFg)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: lease state

    private var thisMacCard: some View {
        card(tr("This Mac"), "lock.shield") {
            VStack(alignment: .leading, spacing: Tok.sm) {
                statusRow(symbol: "arrow.up.forward.app", active: status.controlling != nil,
                          text: status.controlling.map { tr("Controlling {0}", $0) } ?? tr("Not controlling another device"))
                statusRow(symbol: "hand.point.up.left", active: status.controlledBy != nil,
                          text: status.controlledBy.map { tr("Controlled by {0}", $0) + (status.leaseImplicit ? " (trackpad)" : "") }
                              ?? tr("Nobody is controlling this Mac"))
                if let m = status.mirroring {
                    statusRow(symbol: "rectangle.on.rectangle.angled", active: true, text: tr("Screen shared with {0}", m))
                }
                if let n = status.notice {
                    statusRow(symbol: "exclamationmark.triangle", active: false, text: n, warn: true)
                }
            }
            .animation(reduceMotion ? nil : Tok.transition, value: status)
        }
    }

    private func statusRow(symbol: String, active: Bool, text: String, warn: Bool = false) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Tok.sm) {
            Circle()
                .fill(warn ? Tok.destructive : (active ? Tok.accent : Tok.border))
                .frame(width: 7, height: 7)
            Image(systemName: symbol).font(.caption).foregroundStyle(active ? Tok.fg : Tok.mutedFg)
            Text(text)
                .font(.callout)
                .foregroundStyle(active || warn ? Tok.fg : Tok.mutedFg)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}
