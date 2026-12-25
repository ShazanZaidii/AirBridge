import ActivityKit
import AppIntents
import Charts
import SwiftUI
import WidgetKit

@main
struct AirBridgeWidgets: WidgetBundle {
    var body: some Widget {
        BatteriesWidget()
        ScreenTimeWidget()
        SendWidget()
        SendControl()
        TrackpadControl()
        LiveStatusWidget()
    }
}

// MARK: Shared Battery Data

struct GlanceEntry: TimelineEntry { let date: Date; let glance: Glance }

struct GlanceProvider: TimelineProvider {
    static let sample: Glance = {
        var g = Glance()
        g.pct = 78
        g.devices = [
            .init(id: "1", name: "MacBook Pro", plat: "macos", connected: true, pct: 86, charging: true),
            .init(id: "2", name: tr("Pixel"), plat: "android", connected: true, pct: 54),
        ]
        g.accessories = [
            .init(id: "1:ap", hostPeerId: "1", name: "AirPods Pro", kind: "earbuds", pct: 92, charging: false, connected: true),
        ]
        return g
    }()

    func placeholder(in context: Context) -> GlanceEntry { GlanceEntry(date: .now, glance: Self.sample) }
    func getSnapshot(in context: Context, completion: @escaping (GlanceEntry) -> Void) {
        let g = Glance.load()
        completion(GlanceEntry(date: .now, glance: context.isPreview && g.devices.isEmpty && g.accessories.isEmpty ? Self.sample : g))
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<GlanceEntry>) -> Void) {
        completion(Timeline(entries: [GlanceEntry(date: .now, glance: .load())], policy: .after(.now.addingTimeInterval(1800))))
    }
}

/// One battery in the widget: this iPhone, a paired device, or a connected Bluetooth accessory.
struct Cell: Identifiable {
    let id: String
    let name: String
    let symbol: String
    let pct: Int?
    let charging: Bool
    let live: Bool
}

enum AccessorySymbol {
    static func forKind(_ kind: String) -> String {
        switch kind.lowercased() {
        case "earbuds": return "airpodspro"
        case "headphones": return "headphones"
        case "watch": return "applewatch"
        case "speaker": return "hifispeaker"
        case "keyboard": return "keyboard"
        case "mouse", "trackpad": return "computermouse"
        case "laptop", "macos": return "laptopcomputer"
        case "phone", "ios": return "iphone"
        default: return "dot.radiowaves.left.and.right"
        }
    }
}

extension Glance {
    /// This iPhone, then paired devices (known battery & connected first), then connected accessories.
    var cells: [Cell] {
        var out: [Cell] = []
        if let pct {
            out.append(Cell(id: "me", name: name, symbol: "iphone", pct: pct, charging: charging, live: true))
        }
        let sortedDevices = devices.sorted {
            ($0.pct != nil ? 0 : 1, $0.connected ? 0 : 1, $0.name) < ($1.pct != nil ? 0 : 1, $1.connected ? 0 : 1, $1.name)
        }
        out += sortedDevices.map {
            Cell(id: $0.id, name: $0.name, symbol: Platform.symbol($0.plat, id: $0.id), pct: $0.pct, charging: $0.charging, live: $0.connected)
        }
        var seenNames: Set<String> = []
        let sortedAccessories = accessories.sorted {
            ($0.connected ? 0 : 1, $0.name.lowercased()) < ($1.connected ? 0 : 1, $1.name.lowercased())
        }
        for acc in sortedAccessories {
            let norm = acc.name.lowercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")
            guard seenNames.insert(norm).inserted else { continue }
            out.append(Cell(
                id: "acc:\(acc.id)",
                name: acc.name,
                symbol: AccessorySymbol.forKind(acc.kind),
                pct: acc.pct,
                charging: acc.charging,
                live: acc.connected
            ))
        }
        return out
    }
}

// MARK: Batteries Widget

private enum BatteryPalette {
    static let green = Color(red: 0.188, green: 0.820, blue: 0.345)   // #30D158 Apple battery green
    static let red = Color(red: 1.0, green: 0.271, blue: 0.227)       // #FF453A coral red (<= 20%, not charging)
    static let track = Color(red: 0.227, green: 0.227, blue: 0.235)   // #3A3A3C subtle track ring
    static let offline = Color(red: 0.48, green: 0.48, blue: 0.50)    // muted grey when offline
}

struct BatteriesWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AirBridgeBatteries", provider: GlanceProvider()) { e in
            BatteriesView(glance: e.glance)
                .containerBackground(Ink.page, for: .widget)
                .widgetURL(AppLink.home)
        }
        .configurationDisplayName(tr("Batteries"))
        .description(tr("How full your devices were when AirBridge last heard from them."))
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular])
    }
}

struct BatteriesView: View {
    let glance: Glance
    @Environment(\.widgetFamily) private var family

    var body: some View {
        let cells = glance.cells
        switch family {
        case .accessoryCircular:
            let c = cells.first { $0.id != "me" && $0.pct != nil }
            Gauge(value: Double(c?.pct ?? 0), in: 0...100) {
                Image(systemName: c?.symbol ?? "laptopcomputer")
            } currentValueLabel: {
                Text(c?.pct.map { "\($0)" } ?? "--")
            }
            .gaugeStyle(.accessoryCircular)

        case .accessoryRectangular:
            VStack(alignment: .leading, spacing: 2) {
                ForEach(cells.filter { $0.id != "me" }.prefix(3)) { c in
                    HStack {
                        Image(systemName: c.symbol)
                        Text(c.name).lineLimit(1)
                        Spacer()
                        Text(c.pct.map { "\($0)%" } ?? "--")
                    }
                    .font(.caption)
                }
            }

        case .systemMedium:
            if cells.isEmpty {
                empty
            } else if cells.count <= 4 {
                HStack(spacing: 12) {
                    ForEach(0..<4, id: \.self) { i in
                        if i < cells.count {
                            ring(cells[i], style: .mediumSingleRow)
                        } else {
                            placeholderRing(style: .mediumSingleRow)
                        }
                    }
                }
                .padding(.vertical, 2)
            } else {
                VStack(spacing: 8) {
                    ForEach(0..<2, id: \.self) { row in
                        HStack(spacing: 10) {
                            ForEach(0..<4, id: \.self) { col in
                                let i = row * 4 + col
                                if i < cells.count {
                                    ring(cells[i], style: .mediumCompactGrid)
                                } else {
                                    placeholderRing(style: .mediumCompactGrid)
                                }
                            }
                        }
                    }
                }
            }

        default:
            if cells.isEmpty {
                empty
            } else {
                Grid(horizontalSpacing: 12, verticalSpacing: 12) {
                    ForEach(0..<2, id: \.self) { r in
                        GridRow {
                            ForEach(0..<2, id: \.self) { c in
                                let i = r * 2 + c
                                if i < cells.count {
                                    ring(cells[i], style: .smallGrid)
                                } else {
                                    placeholderRing(style: .smallGrid)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private enum RingStyle {
        case smallGrid
        case mediumSingleRow
        case mediumCompactGrid

        var strokeWidth: CGFloat {
            switch self {
            case .smallGrid: return 5.5
            case .mediumSingleRow: return 6.0
            case .mediumCompactGrid: return 4.2
            }
        }

        var iconSize: CGFloat {
            switch self {
            case .smallGrid: return 18
            case .mediumSingleRow: return 22
            case .mediumCompactGrid: return 14
            }
        }

        var boltSize: CGFloat {
            switch self {
            case .smallGrid: return 9
            case .mediumSingleRow: return 10
            case .mediumCompactGrid: return 7.5
            }
        }

        var ringDiameter: CGFloat? {
            switch self {
            case .smallGrid: return nil
            case .mediumSingleRow: return 62
            case .mediumCompactGrid: return 40
            }
        }
    }

    private var empty: some View {
        Text(tr("Open AirBridge to connect your devices"))
            .font(.system(size: 13))
            .foregroundStyle(Ink.secondary)
            .multilineTextAlignment(.center)
    }

    private func ringColor(for c: Cell) -> Color {
        guard c.live else { return BatteryPalette.offline }
        if let p = c.pct, p <= 20 && !c.charging { return BatteryPalette.red }
        return BatteryPalette.green
    }

    private func ring(_ c: Cell, style: RingStyle) -> some View {
        let stroke = style.strokeWidth
        let circle = ZStack {
            Circle().stroke(BatteryPalette.track, lineWidth: stroke)
            if let p = c.pct {
                Circle()
                    .trim(from: 0, to: CGFloat(max(0, min(100, p))) / 100)
                    .stroke(ringColor(for: c), style: StrokeStyle(lineWidth: stroke, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            Image(systemName: c.symbol)
                .font(.system(size: style.iconSize, weight: .medium))
                .foregroundStyle(c.live ? Ink.text : Ink.tertiary)
        }
        .overlay(alignment: .top) {
            if c.charging {
                Image(systemName: "bolt.fill")
                    .font(.system(size: style.boltSize, weight: .bold))
                    .foregroundStyle(.white)
                    .padding(style == .mediumCompactGrid ? 2.5 : 3)
                    .background(Ink.page, in: Circle())
                    .offset(y: -(stroke * 0.5 + (style == .mediumCompactGrid ? 3 : 4)))
            }
        }
        .padding(.top, style == .mediumCompactGrid ? 3 : 4)

        return VStack(spacing: style == .mediumSingleRow ? 5 : 3) {
            if let d = style.ringDiameter {
                circle.frame(width: d, height: d)
            } else {
                circle.aspectRatio(1, contentMode: .fit)
            }
            if style == .mediumSingleRow {
                Text(c.pct.map { "\($0)%" } ?? "--")
                    .font(.system(size: 14, weight: .semibold, design: .rounded))
                    .foregroundStyle(c.live ? Ink.text : Ink.secondary)
                    .monospacedDigit()
                Text(c.name)
                    .font(.system(size: 11))
                    .foregroundStyle(Ink.secondary)
                    .lineLimit(1)
            } else if style == .mediumCompactGrid {
                Text(c.pct.map { "\($0)%" } ?? "--")
                    .font(.system(size: 11, weight: .semibold, design: .rounded))
                    .foregroundStyle(c.live ? Ink.text : Ink.secondary)
                    .monospacedDigit()
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(c.name), \(c.pct.map { "\($0)%" } ?? tr("battery unknown"))\(c.charging ? ", " + tr("charging") : "")")
    }

    private func placeholderRing(style: RingStyle) -> some View {
        let circle = Circle()
            .stroke(BatteryPalette.track.opacity(0.65), lineWidth: style.strokeWidth)
            .padding(.top, style == .mediumCompactGrid ? 3 : 4)
        return VStack(spacing: style == .mediumSingleRow ? 5 : 3) {
            if let d = style.ringDiameter {
                circle.frame(width: d, height: d)
            } else {
                circle.aspectRatio(1, contentMode: .fit)
            }
            if style == .mediumSingleRow {
                Text(" ").font(.system(size: 14, weight: .semibold, design: .rounded))
                Text(" ").font(.system(size: 11))
            } else if style == .mediumCompactGrid {
                Text(" ").font(.system(size: 11, weight: .semibold, design: .rounded))
            }
        }
        .frame(maxWidth: .infinity)
    }
}

// MARK: Screen Time Widget

private enum ScreenTimePalette {
    static let blue = Color(red: 0.36, green: 0.62, blue: 1.0)            // #5C9EFF AirBridge blue
    static let background = Color(red: 30 / 255, green: 30 / 255, blue: 32 / 255)
}

struct ScreenTimeEntry: TimelineEntry {
    let date: Date
    let glance: ScreenTimeGlance
}

struct ScreenTimeProvider: TimelineProvider {
    static let sample: ScreenTimeGlance = {
        let cal = Calendar.current
        let now = Date()
        let hours = [4.9, 6.2, 5.4, 7.1, 6.4, 5.8, 5.7]
        let trend = hours.enumerated().map { i, h in
            let d = cal.date(byAdding: .day, value: -(hours.count - 1 - i), to: now) ?? now
            return ScreenTimeGlance.DayPoint(day: ScreenTimeGlance.dayKey(for: d, calendar: cal), seconds: Int(h * 3600))
        }
        return ScreenTimeGlance(
            dayKey: ScreenTimeGlance.dayKey(for: now, calendar: cal),
            todaySeconds: 5 * 3600 + 42 * 60,
            averageSeconds: 6 * 3600 + 7 * 60,
            trend: trend,
            hours: [],
            topApps: [
                .init(id: "whatsapp", name: "WhatsApp", seconds: 1 * 3600 + 52 * 60, platform: "android"),
                .init(id: "xcode", name: "Xcode", seconds: 1 * 3600 + 28 * 60, platform: "macos"),
                .init(id: "youtube", name: "YouTube", seconds: 1 * 3600 + 5 * 60, platform: "android"),
            ],
            deviceCount: 2,
            updated: now
        )
    }()

    func placeholder(in context: Context) -> ScreenTimeEntry {
        ScreenTimeEntry(date: .now, glance: Self.sample)
    }

    func getSnapshot(in context: Context, completion: @escaping (ScreenTimeEntry) -> Void) {
        let g = ScreenTimeGlance.load()
        completion(ScreenTimeEntry(date: .now, glance: context.isPreview && g.isEmpty ? Self.sample : g))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<ScreenTimeEntry>) -> Void) {
        let now = Date()
        completion(Timeline(entries: [ScreenTimeEntry(date: now, glance: .load())], policy: .after(now.addingTimeInterval(3600))))
    }
}

struct ScreenTimeWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: ScreenTimeGlance.widgetKind, provider: ScreenTimeProvider()) { entry in
            ScreenTimeWidgetView(entry: entry)
                .containerBackground(ScreenTimePalette.background, for: .widget)
                .widgetURL(AppLink.screenTime)
        }
        .configurationDisplayName(tr("Screen Time"))
        .description(tr("Screen time from your phone, PCs and Macs, together."))
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

private struct ScreenTimeWidgetView: View {
    let entry: ScreenTimeEntry
    @Environment(\.widgetFamily) private var family

    private var glance: ScreenTimeGlance { entry.glance }

    private var subtitle: String {
        let today = ScreenTimeGlance.dayKey(for: entry.date)
        let prefix = (glance.dayKey.isEmpty || glance.dayKey == today) ? tr("Today") : tr("Last synced")
        return prefix + " · " + tr("All devices")
    }

    var body: some View {
        if glance.isEmpty {
            emptyState
        } else if family == .systemMedium {
            mediumBody
        } else {
            smallBody
        }
    }

    private var smallBody: some View {
        let delta = ScreenTimeGlance.formatDelta(today: glance.todaySeconds, average: glance.averageSeconds)
        return VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(ScreenTimeGlance.formatDuration(glance.todaySeconds))
                        .font(.system(size: 25, weight: .semibold, design: .rounded))
                        .foregroundStyle(Ink.text)
                        .minimumScaleFactor(0.6)
                        .lineLimit(1)
                    Spacer(minLength: 2)
                    if let delta {
                        HStack(spacing: 1) {
                            Image(systemName: delta.up ? "arrow.up.right" : "arrow.down.right")
                            Text(delta.text)
                        }
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(Ink.secondary)
                        .lineLimit(1)
                    }
                }
                Text(subtitle)
                    .font(.system(size: 11))
                    .foregroundStyle(Ink.secondary)
                    .lineLimit(1)
            }

            ScreenTimeCurve(glance: glance, now: entry.date)
                .frame(maxHeight: .infinity)

            if let top = glance.topApps.first {
                HStack(spacing: 4) {
                    Text(top.name)
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(Ink.text.opacity(0.9))
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(ScreenTimeGlance.formatDuration(top.seconds))
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(Ink.secondary)
                        .monospacedDigit()
                }
            }
        }
    }

    private var mediumBody: some View {
        let delta = ScreenTimeGlance.formatDelta(today: glance.todaySeconds, average: glance.averageSeconds)
        let topApps = Array(glance.topApps.prefix(3))
        let maxAppSeconds = max(1, topApps.first?.seconds ?? 1)

        return HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(ScreenTimeGlance.formatDuration(glance.todaySeconds))
                            .font(.system(size: 27, weight: .semibold, design: .rounded))
                            .foregroundStyle(Ink.text)
                            .minimumScaleFactor(0.65)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(.system(size: 11))
                            .foregroundStyle(Ink.secondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 2)
                    if let delta {
                        VStack(alignment: .trailing, spacing: 1) {
                            HStack(spacing: 2) {
                                Image(systemName: delta.up ? "arrow.up.right" : "arrow.down.right")
                                Text(delta.text)
                            }
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(Ink.text)
                            .lineLimit(1)
                            Text(tr("vs avg"))
                                .font(.system(size: 9))
                                .foregroundStyle(Ink.secondary)
                        }
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }
                }

                ScreenTimeCurve(glance: glance, now: entry.date)
                    .frame(maxHeight: .infinity)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)

            Rectangle()
                .fill(Color.white.opacity(0.08))
                .frame(width: 0.5)
                .padding(.vertical, 4)

            VStack(alignment: .leading, spacing: 10) {
                if topApps.isEmpty {
                    Spacer(minLength: 0)
                    Text(tr("No apps yet"))
                        .font(.system(size: 12))
                        .foregroundStyle(Ink.secondary)
                    Spacer(minLength: 0)
                } else {
                    ForEach(topApps) { app in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 6) {
                                Text(app.name)
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(Ink.text)
                                    .lineLimit(1)
                                Spacer(minLength: 4)
                                Text(ScreenTimeGlance.formatDuration(app.seconds))
                                    .font(.system(size: 11, weight: .semibold, design: .rounded))
                                    .foregroundStyle(Ink.secondary)
                                    .monospacedDigit()
                                    .lineLimit(1)
                            }
                            GeometryReader { g in
                                ZStack(alignment: .leading) {
                                    Capsule().fill(Color.white.opacity(0.10))
                                    Capsule()
                                        .fill(ScreenTimePalette.blue)
                                        .frame(width: max(6, g.size.width * CGFloat(app.seconds) / CGFloat(maxAppSeconds)))
                                }
                            }
                            .frame(height: 4)
                        }
                    }
                }
            }
            .frame(width: 130, alignment: .leading)
        }
    }

    private var emptyState: some View {
        VStack(alignment: .leading, spacing: 6) {
            Image(systemName: "hourglass")
                .font(.system(size: family == .systemSmall ? 20 : 22, weight: .medium))
                .foregroundStyle(ScreenTimePalette.blue)
            Text(tr("No screen time yet"))
                .font(.system(size: family == .systemSmall ? 14 : 15, weight: .semibold))
                .foregroundStyle(Ink.text)
            Text(tr("Connect your phone or PC with AirBridge and it shows up here."))
                .font(.system(size: 12))
                .foregroundStyle(Ink.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct ScreenTimeCurve: View {
    let glance: ScreenTimeGlance
    let now: Date

    private struct CurvePoint: Identifiable {
        let id: Int
        let x: Double
        let hours: Double
    }

    private var series: (points: [CurvePoint], isDaily: Bool) {
        let daily: [CurvePoint] = glance.trend.enumerated().map { i, pt in
            CurvePoint(id: i, x: Double(i), hours: Double(max(0, pt.seconds)) / 3600.0)
        }
        let hasPriorDays = glance.trend.dropLast().contains { $0.seconds > 0 }
        if daily.count >= 2 && hasPriorDays {
            return (daily, true)
        }
        if glance.hours.count == 24, glance.hours.contains(where: { $0 > 0 }) {
            let nowHour = Calendar.current.component(.hour, from: now)
            let lastNonZero = glance.hours.lastIndex(where: { $0 > 0 }) ?? nowHour
            let endHour = min(23, max(nowHour, lastNonZero))
            var running = 0
            var pts: [CurvePoint] = [CurvePoint(id: 0, x: 0, hours: 0)]
            for h in 0...endHour {
                running += max(0, glance.hours[h])
                pts.append(CurvePoint(id: h + 1, x: Double(h + 1), hours: Double(running) / 3600.0))
            }
            return (pts, false)
        }
        let todayH = Double(max(0, glance.todaySeconds)) / 3600.0
        return ([CurvePoint(id: 0, x: 0, hours: 0), CurvePoint(id: 1, x: 1, hours: todayH)], false)
    }

    var body: some View {
        let data = series
        let pts = data.points
        let maxY = max(1.0, (pts.map(\.hours).max() ?? 1.0), Double(glance.averageSeconds ?? 0) / 3600.0)
        let maxX = max(1.0, pts.last?.x ?? 1.0)

        Chart {
            ForEach(pts) { p in
                AreaMark(x: .value("T", p.x), y: .value("H", p.hours))
                    .interpolationMethod(.monotone)
                    .foregroundStyle(
                        LinearGradient(
                            colors: [ScreenTimePalette.blue.opacity(0.36), ScreenTimePalette.blue.opacity(0.02)],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                LineMark(x: .value("T", p.x), y: .value("H", p.hours))
                    .interpolationMethod(.monotone)
                    .foregroundStyle(ScreenTimePalette.blue)
                    .lineStyle(StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round))
            }
            if data.isDaily, let avg = glance.averageSeconds, avg > 0 {
                RuleMark(y: .value("Avg", Double(avg) / 3600.0))
                    .foregroundStyle(Ink.secondary.opacity(0.45))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [3, 3]))
            }
            if let last = pts.last {
                PointMark(x: .value("T", last.x), y: .value("H", last.hours))
                    .foregroundStyle(ScreenTimePalette.blue)
                    .symbolSize(26)
            }
        }
        .chartXScale(domain: 0...maxX, range: .plotDimension(padding: 4))
        .chartYScale(domain: 0...(maxY * 1.15))
        .chartXAxis(.hidden)
        .chartYAxis(.hidden)
    }
}

// MARK: Send clipboard

struct SendWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AirBridgeSend", provider: GlanceProvider()) { e in
            SendView(glance: e.glance).containerBackground(Ink.page, for: .widget)
        }
        .configurationDisplayName(tr("Send clipboard"))
        .description(tr("Sends what you copied, to every device or just one."))
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular])
    }
}

struct SendView: View {
    let glance: Glance
    @Environment(\.widgetFamily) private var family

    var body: some View {
        switch family {
        case .accessoryCircular:
            ZStack { AccessoryWidgetBackground(); Image(systemName: "doc.on.clipboard").font(.system(size: 20, weight: .medium)) }.widgetURL(AppLink.send())
        case .systemMedium:
            VStack(alignment: .leading, spacing: 10) {
                Label(tr("Send clipboard to"), systemImage: "doc.on.clipboard").font(.system(size: 13, weight: .medium)).foregroundStyle(Ink.secondary)
                HStack(spacing: 8) {
                    tile(tr("All"), "square.stack.3d.up", AppLink.send())
                    ForEach(glance.devices.prefix(3)) { d in tile(d.name, Platform.symbol(d.plat), AppLink.send(to: d.id)) }
                }
            }
        default:
            VStack(alignment: .leading) {
                Image(systemName: "doc.on.clipboard").font(.system(size: 26, weight: .medium)).foregroundStyle(Ink.text)
                Spacer()
                Text(tr("Send clipboard")).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
                Text(glance.devices.isEmpty ? tr("No devices yet") : glance.devices.count == 1 ? tr("to {0}", glance.devices[0].name) : tr("to {0} devices", glance.devices.count))
                    .font(.system(size: 13)).foregroundStyle(Ink.secondary).lineLimit(1)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .widgetURL(AppLink.send())
        }
    }

    private func tile(_ name: String, _ symbol: String, _ url: URL) -> some View {
        Link(destination: url) {
            VStack(spacing: 7) {
                Image(systemName: symbol).font(.system(size: 20, weight: .medium))
                Text(name).font(.system(size: 11, weight: .medium)).lineLimit(1)
            }
            .foregroundStyle(Ink.text).padding(.horizontal, 4).frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Ink.raised, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
    }
}

// MARK: Control Center, Lock Screen buttons, Action Button

struct SendControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "com.shazan.AirBridge.iOS.send") {
            ControlWidgetButton(action: OpenAndSendIntent()) { Label(tr("Send Clipboard"), systemImage: "doc.on.clipboard") }
        }
        .displayName(.init(stringLiteral: tr("Send Clipboard")))
        .description(.init(stringLiteral: tr("Sends what you copied to your devices.")))
    }
}

struct TrackpadControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "com.shazan.AirBridge.iOS.trackpad") {
            ControlWidgetButton(action: OpenTrackpadIntent()) { Label(tr("Trackpad"), systemImage: "rectangle.and.hand.point.up.left") }
        }
        .displayName(.init(stringLiteral: tr("Trackpad")))
        .description(.init(stringLiteral: tr("This iPhone as your computer's trackpad.")))
    }
}

// MARK: Live Activity

struct LiveStatusWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: LiveStatus.self) { ctx in
            VStack(alignment: .leading, spacing: 11) {
                Label(tr("Send clipboard"), systemImage: "doc.on.clipboard").font(.system(size: 14, weight: .semibold)).foregroundStyle(Ink.text)
                buttons(ctx.state.devices)
            }
            .padding(15)
            .activityBackgroundTint(Ink.page.opacity(0.85))
            .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { ctx in
            DynamicIsland {
                DynamicIslandExpandedRegion(.center) { Text(tr("Send clipboard")).font(.system(size: 14, weight: .semibold)) }
                DynamicIslandExpandedRegion(.bottom) { buttons(ctx.state.devices) }
            } compactLeading: {
                Image(systemName: "doc.on.clipboard").font(.system(size: 13, weight: .medium))
            } compactTrailing: {
                Text("\(ctx.state.devices.count)").font(.system(size: 13, weight: .semibold))
            } minimal: {
                Image(systemName: "doc.on.clipboard").font(.system(size: 12, weight: .medium))
            }
            .widgetURL(AppLink.send())
        }
    }

    private func buttons(_ devices: [Glance.Device]) -> some View {
        HStack(spacing: 8) {
            ForEach(devices.prefix(3)) { d in
                Link(destination: AppLink.send(to: d.id)) {
                    Label(d.name, systemImage: Platform.symbol(d.plat)).font(.system(size: 13, weight: .medium)).lineLimit(1).foregroundStyle(Ink.text)
                        .padding(.horizontal, 8).frame(maxWidth: .infinity, minHeight: 42)
                        .background(Ink.raised, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
            }
        }
    }
}
