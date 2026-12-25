import Foundation
import CoreGraphics

nonisolated enum ScreenEdge: String, CaseIterable, Sendable {
    case left, right, top, bottom

    var opposite: ScreenEdge {
        switch self {
        case .left: return .right
        case .right: return .left
        case .top: return .bottom
        case .bottom: return .top
        }
    }
    /// left/right edges run top→bottom (along = y); top/bottom run left→right (along = x).
    var isVertical: Bool { self == .left || self == .right }
}

/// Where along an edge a device sits: start (top/left), middle, or end (bottom/right).
nonisolated enum EdgeAlign: Int, CaseIterable, Sendable {
    case start, middle, end
}

/// Where a peer sits around the Mac. `start`/`end` are fractions [0,1] of the union of all
/// displays along that edge, so placements survive resolution and arrangement changes.
nonisolated struct Placement: Equatable, Sendable {
    var edge: ScreenEdge?          // nil = parked (never a portal)
    var start: Double = 0
    var end: Double = 1
    var name: String = ""
}

/// Per-peer edge assignment, persisted in UserDefaults keyed by peer id. Thread-safe.
nonisolated final class Layout: @unchecked Sendable {
    static let shared = Layout()
    static let changed = Notification.Name("AirBridgeLayoutChanged")
    private static let defaultsKey = "AirBridge.layout.v2"

    private let lock = NSLock()
    private var map: [String: Placement] = [:]

    private static let least = 0.1
    private static func near(_ a: Double, _ b: Double) -> Bool { abs(a - b) < 0.011 }
    private static func mid(_ p: Placement) -> Double { (p.start + p.end) / 2 }

    /// Puts `id` on `edge` (nil parks it), §8.1 "Sharing an edge". A device that joins others there shares the edge with them in
    /// equal parts; making one longer or shorter moves the border to the next one; nobody ever disappears or overlaps. Returns
    /// the ids whose place changed, the moved one first. Pure (tests), the same rules as on Windows and Linux.
    static func place(_ map: inout [String: Placement], _ id: String, edge: ScreenEdge?, start: Double, end: Double, name: String) -> [String] {
        let old = map[id]
        let size = min(1, max(least, abs(end - start))), a0 = min(max(0, min(start, end)), 1 - size)
        var moved = [id]
        func on(_ e: ScreenEdge) -> [String] {
            map.filter { $0.key != id && $0.value.edge == e }.sorted { (mid($0.value), $0.key) < (mid($1.value), $1.key) }.map(\.key)
        }
        if let old, let was = old.edge, was != edge {
            // The one next to the gap it leaves takes it.
            let left = on(was)
            if let up = left.first(where: { near(map[$0]!.end, old.start) }) { map[up]!.end = old.end; moved.append(up) }
            else if let down = left.first(where: { near(map[$0]!.start, old.end) }) { map[down]!.start = old.start; moved.append(down) }
        }
        map[id] = Placement(edge: edge, start: a0, end: a0 + size, name: name)
        guard let edge else { return moved }
        let others = on(edge)
        guard !others.isEmpty else { return moved }
        func parts(_ row: [String], equal: Bool) {
            let all = row.reduce(0) { $0 + map[$1]!.end - map[$1]!.start }
            var at = 0.0
            for k in row {
                let own = map[k]!.end - map[k]!.start
                let part = equal ? 1 / Double(row.count) : all > 1 ? own / all : own
                map[k]!.start = at; map[k]!.end = min(1, at + part)
                at += part
            }
        }
        let m = a0 + size / 2
        guard let old, old.edge == edge else {
            let at = others.firstIndex { mid(map[$0]!) > m } ?? others.count
            parts(Array(others[..<at]) + [id] + Array(others[at...]), equal: true)
            return moved + others
        }
        let wasMid = mid(old)
        let before = others.filter { mid(map[$0]!) < wasMid }, after = others.filter { mid(map[$0]!) >= wasMid }
        if abs(size - (old.end - old.start)) < 0.005 {
            // Moved along the edge: past the middle of another one they change places, otherwise it stops at it.
            if before.contains(where: { mid(map[$0]!) >= m }) || after.contains(where: { mid(map[$0]!) <= m }) {
                let at = m > wasMid ? others.lastIndex { mid(map[$0]!) <= m }.map { $0 + 1 } ?? 0 : others.firstIndex { mid(map[$0]!) >= m } ?? others.count
                parts(Array(others[..<at]) + [id] + Array(others[at...]), equal: false)
                return moved + others
            }
            let lo = before.last.map { map[$0]!.end } ?? 0, hi = after.first.map { map[$0]!.start } ?? 1
            let a = min(max(a0, lo), max(lo, hi - size))
            map[id]!.start = a; map[id]!.end = a + size
            return moved
        }
        // Made longer or shorter: the border moves, and the next one with it.
        var a = max(a0, Double(before.count) * least), b = min(a0 + size, 1 - Double(after.count) * least)
        if b - a < least { if before.isEmpty { b = a + least } else { a = b - least } }
        map[id]!.start = a; map[id]!.end = b
        var at = b, border = old.end
        for k in after {
            let o = map[k]!
            if !near(o.start, border), o.start >= at { break }
            let e = max(o.end, at + least)
            map[k]!.start = at; map[k]!.end = e; moved.append(k)
            if near(e, o.end) { break }
            at = e; border = o.end
        }
        at = a; border = old.start
        for k in before.reversed() {
            let o = map[k]!
            if !near(o.end, border), o.end <= at { break }
            let st = min(o.start, at - least)
            map[k]!.start = st; map[k]!.end = at; moved.append(k)
            if near(st, o.start) { break }
            at = st; border = o.start
        }
        return moved
    }

    /// How much of its edge a device gets: from the end it already holds on to, or around its middle when it is alone.
    static func sized(_ map: [String: Placement], _ id: String, _ want: Double) -> (Double, Double)? {
        guard let p = map[id], p.edge != nil else { return nil }
        let size = min(1, max(least, want))
        let others = map.filter { $0.key != id && $0.value.edge == p.edge }.values
        if others.contains(where: { mid($0) > mid(p) }) { return (p.start, min(1, p.start + size)) }
        if !others.isEmpty { return (max(0, p.end - size), p.end) }
        let a = min(max(0, mid(p) - size / 2), 1 - size)
        return (a, a + size)
    }

    /// The user set how much of its edge a device gets (0.1 to 1).
    func resize(_ id: String, to size: Double) {
        let map = all()
        guard let p = map[id], let (a, b) = Self.sized(map, id, size) else { return }
        userPlaced(id, edge: p.edge, start: a, end: b, name: p.name)
    }

    /// Moves `id` to the start, middle, or end of its edge. If it currently fills the edge (>= 0.99), shrinks to 0.5 first.
    static func aligned(_ map: [String: Placement], _ id: String, to align: EdgeAlign) -> (Double, Double)? {
        guard let p = map[id], p.edge != nil else { return nil }
        let raw = p.end - p.start
        let size = raw >= 0.99 ? 0.5 : min(1, max(least, raw))
        switch align {
        case .start: return (0, size)
        case .middle: return ((1 - size) / 2, (1 + size) / 2)
        case .end: return (1 - size, 1)
        }
    }

    /// Aligns `id` to the start, middle, or end of its edge.
    func align(_ id: String, to align: EdgeAlign) {
        let map = all()
        guard let p = map[id], let (a, b) = Self.aligned(map, id, to: align) else { return }
        userPlaced(id, edge: p.edge, start: a, end: b, name: p.name)
    }

    private init() {
        let raw = UserDefaults.standard.dictionary(forKey: Self.defaultsKey) as? [String: [String: Any]] ?? [:]
        for (id, d) in raw {
            let edge = (d["edge"] as? String).flatMap(ScreenEdge.init(rawValue:))
            map[id] = Placement(edge: edge,
                                start: (d["start"] as? Double) ?? 0,
                                end: (d["end"] as? Double) ?? 1,
                                name: (d["name"] as? String) ?? "")
        }
        // Devices an older version pushed off an edge (only one fits) get a place again, once.
        if !UserDefaults.standard.bool(forKey: "AirBridge.layout.replaced") {
            UserDefaults.standard.set(true, forKey: "AirBridge.layout.replaced")
            map = map.filter { $0.value.edge != nil }
            persistLocked()
        }
    }

    /// The devices on `edge`, in order along it.
    func assignments(for edge: ScreenEdge) -> [(id: String, placement: Placement)] {
        lock.lock(); defer { lock.unlock() }
        return map.filter { $0.value.edge == edge }.sorted { $0.value.start < $1.value.start }.map { ($0.key, $0.value) }
    }

    func placement(for id: String) -> Placement? {
        lock.lock(); defer { lock.unlock() }
        return map[id]
    }

    func all() -> [String: Placement] {
        lock.lock(); defer { lock.unlock() }
        return map
    }

    /// A reinstalled device keeps the spot you gave it: its placement moves from the old id to the new one (if the new
    /// one has none yet).
    func migrate(from old: String, to new: String) {
        lock.lock()
        guard old != new, let p = map[old] else { lock.unlock(); return }
        if map[new] == nil { map[new] = p }
        map[old] = nil
        persistLocked()
        lock.unlock()
        notify()
    }

    /// Forget the placement of a device that is no longer paired.
    func remove(_ id: String) {
        lock.lock()
        guard map.removeValue(forKey: id) != nil else { lock.unlock(); return }
        persistLocked()
        lock.unlock()
        notify()
    }

    /// Drop every placement whose device is no longer paired (dead ids from reinstalls, forgotten devices).
    func prune(keeping ids: Set<String>) {
        lock.lock()
        let dead = map.keys.filter { !ids.contains($0) }
        guard !dead.isEmpty else { lock.unlock(); return }
        for id in dead { map[id] = nil }
        persistLocked()
        lock.unlock()
        notify()
    }

    /// The user put a device somewhere: it is saved, and every computer whose side changed is told where this Mac is now
    /// (`ctl_side`), so both arrangements agree.
    func userPlaced(_ id: String, edge: ScreenEdge?, start: Double, end: Double, name: String) {
        let moved = set(id, edge: edge, start: start, end: end, name: name)
        let peers = PeerBus.shared.peers()
        for id in moved {
            guard let p = placement(for: id), let e = p.edge, peers.contains(where: { $0.id == id && $0.caps.contains("ctl_pass") }) else { continue }
            var side: [String: Any] = ["t": "ctl_side", "edge": e.opposite.rawValue]
            // A shared edge is this Mac's own business: over there this Mac keeps the part it has.
            if assignments(for: e).count == 1 { side["start"] = Msg.round(p.start, 10000); side["end"] = Msg.round(p.end, 10000) }
            PeerBus.shared.send(to: id, side)
        }
    }

    /// Assigns `id` to `edge` (nil parks it); others already there share the edge with it (`place`).
    @discardableResult
    func set(_ id: String, edge: ScreenEdge?, start: Double, end: Double, name: String) -> [String] {
        lock.lock()
        let moved = Self.place(&map, id, edge: edge, start: start, end: end, name: name)
        persistLocked()
        lock.unlock()
        notify()
        return moved
    }

    /// First-seen controllable peers get a free LEFT or RIGHT edge with a middle span (§8.1: never the top or
    /// bottom edge, which are the menu bar and the Dock). Everything else is placed by the user in Display Arrangement.
    func autoAssign(_ peers: [PeerInfo]) {
        lock.lock()
        var changed = false
        for peer in peers where map[peer.id] == nil {
            let used = Set(map.values.compactMap(\.edge))
            let edge = [ScreenEdge.right, .left].first { !used.contains($0) }
            map[peer.id] = Placement(edge: edge, start: 0.25, end: 0.75, name: peer.name)
            changed = true
        }
        for peer in peers where map[peer.id] != nil && map[peer.id]!.name != peer.name {
            map[peer.id]!.name = peer.name
            changed = true
        }
        if changed { persistLocked() }
        lock.unlock()
        if changed { notify() }
    }

    private func persistLocked() {
        var raw: [String: [String: Any]] = [:]
        for (id, p) in map {
            var d: [String: Any] = ["start": p.start, "end": p.end, "name": p.name]
            if let e = p.edge { d["edge"] = e.rawValue }
            raw[id] = d
        }
        // Written on its own queue, never under `lock`: UserDefaults tells SwiftUI's @AppStorage at once, on this thread, and
        // that waits for the main thread, which may be waiting for `lock` (Displays view reading the layout). A device
        // paired while SwiftUI redrew froze the whole app. Queued in the order the changes were made, so the newest wins.
        let key = Self.defaultsKey
        Self.saves.async { UserDefaults.standard.set(raw, forKey: key) }
    }

    private static let saves = DispatchQueue(label: "com.shazan.airbridge.layout.save")

    private func notify() {
        DispatchQueue.main.async { NotificationCenter.default.post(name: Layout.changed, object: nil) }
    }
}

/// Snapshot of all active displays in global CG coordinates (points, top-left origin, y down).
nonisolated struct DisplayGeometry: Sendable {
    let rects: [CGRect]
    let mainRect: CGRect
    let union: CGRect

    static func current() -> DisplayGeometry {
        var count: UInt32 = 0
        CGGetActiveDisplayList(0, nil, &count)
        var ids = [CGDirectDisplayID](repeating: 0, count: Int(max(count, 1)))
        CGGetActiveDisplayList(count, &ids, &count)
        var rects: [CGRect] = []
        for id in ids.prefix(Int(count)) {
            // Mirrored secondaries share a rect with their master; skip them.
            if CGDisplayIsInMirrorSet(id) != 0 && CGDisplayMirrorsDisplay(id) != kCGNullDirectDisplay { continue }
            rects.append(CGDisplayBounds(id))
        }
        let main = CGDisplayBounds(CGMainDisplayID())
        if rects.isEmpty { rects = [main] }
        return DisplayGeometry(rects: rects, mainRect: main,
                               union: rects.dropFirst().reduce(rects[0]) { $0.union($1) })
    }

    /// Display that contains `p`, with half a point of tolerance on the max edges.
    func display(at p: CGPoint) -> CGRect? {
        rects.first { $0.contains(p) } ??
        rects.first { p.x >= $0.minX - 0.5 && p.x <= $0.maxX + 0.5 && p.y >= $0.minY - 0.5 && p.y <= $0.maxY + 0.5 }
    }

    func contains(_ p: CGPoint) -> Bool { rects.contains { $0.contains(p) } }

    /// Nearest point that lies on some display.
    func clamp(_ p: CGPoint) -> CGPoint {
        var best = p, bestD = CGFloat.infinity
        for r in rects {
            let c = CGPoint(x: min(max(p.x, r.minX), r.maxX - 1), y: min(max(p.y, r.minY), r.maxY - 1))
            let d = hypot(c.x - p.x, c.y - p.y)
            if d < bestD { bestD = d; best = c }
        }
        return best
    }

    /// Global coordinate range along `edge` for a fractional span of the union.
    func span(_ edge: ScreenEdge, _ a: Double, _ b: Double) -> (CGFloat, CGFloat) {
        let lo = edge.isVertical ? union.minY : union.minX
        let len = edge.isVertical ? union.height : union.width
        return (lo + len * a, lo + len * b)
    }

    /// Fraction of the union along `edge` for a global coordinate.
    func fraction(_ edge: ScreenEdge, _ along: CGFloat) -> Double {
        let lo = edge.isVertical ? union.minY : union.minX
        let len = edge.isVertical ? union.height : union.width
        return Double(max(0, min(1, (along - lo) / max(1, len))))
    }

    /// True if `p` (on display `r`) sits on the outer `edge` of the desktop - no display beyond it.
    func isOuter(_ p: CGPoint, of r: CGRect, _ edge: ScreenEdge) -> Bool {
        switch edge {
        case .left: return p.x <= r.minX + 0.5 && !contains(CGPoint(x: r.minX - 2, y: p.y))
        case .right: return p.x >= r.maxX - 1.5 && !contains(CGPoint(x: r.maxX + 1, y: p.y))
        case .top: return p.y <= r.minY + 0.5 && !contains(CGPoint(x: p.x, y: r.minY - 2))
        case .bottom: return p.y >= r.maxY - 1.5 && !contains(CGPoint(x: p.x, y: r.maxY + 1))
        }
    }

    /// Point on the outermost display boundary of `edge` at global coordinate `along`,
    /// moved `inset` points inward.
    func edgePoint(_ edge: ScreenEdge, along: CGFloat, inset: CGFloat) -> CGPoint {
        let covering = rects.filter {
            edge.isVertical ? (along >= $0.minY && along < $0.maxY) : (along >= $0.minX && along < $0.maxX)
        }
        var a = along
        var pool = covering
        if pool.isEmpty {
            // Gap in an irregular arrangement: use the nearest display and clamp onto it.
            let near = rects.min { l, r in
                let dl = edge.isVertical ? max(l.minY - along, along - l.maxY) : max(l.minX - along, along - l.maxX)
                let dr = edge.isVertical ? max(r.minY - along, along - r.maxY) : max(r.minX - along, along - r.maxX)
                return dl < dr
            } ?? mainRect
            pool = [near]
            a = edge.isVertical ? min(max(along, near.minY), near.maxY - 1) : min(max(along, near.minX), near.maxX - 1)
        }
        switch edge {
        case .left:   return CGPoint(x: pool.map(\.minX).min()! + inset, y: a)
        case .right:  return CGPoint(x: pool.map(\.maxX).max()! - 1 - inset, y: a)
        case .top:    return CGPoint(x: a, y: pool.map(\.minY).min()! + inset)
        case .bottom: return CGPoint(x: a, y: pool.map(\.maxY).max()! - 1 - inset)
        }
    }
}
