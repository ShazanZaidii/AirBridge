import Foundation
import IOBluetooth
import IOKit.ps
import notify

/// Tells devices that list batteries (`battery_sink`: Windows, Linux, iOS) how full this Mac's battery and connected
/// Bluetooth/USB accessories are (`dev_battery`, docs/protocol.md §14). Checked on power-source change notifications,
/// when peers connect, and every 30 s as a safety net; sent only when something changed, plus once to each newly
/// connected sink.
nonisolated final class MacBatterySharer: @unchecked Sendable {
    static let shared = MacBatterySharer()

    private let queue = DispatchQueue(label: "com.shazan.airbridge.battery-share")
    private var sentTo: Set<String> = []
    private var last: Snapshot?
    private var timer: DispatchSourceTimer?
    private var powerSourceRunLoopSource: CFRunLoopSource?
    private var accessoryNotifyToken: Int32 = NOTIFY_TOKEN_INVALID
    private var pendingCheck: DispatchWorkItem?

    struct Level: Equatable, Sendable { let pct: Int; let charging: Bool }
    struct Accessory: Equatable, Sendable {
        let id: String
        let name: String
        let kind: String
        let pct: Int
        let charging: Bool
    }
    private struct Snapshot: Equatable {
        let level: Level?
        let accessories: [Accessory]
    }

    /// The internal battery: percent and charging (charging, or full on power).
    static func read() -> Level? {
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] else { return nil }
        for ps in list {
            guard let d = IOPSGetPowerSourceDescription(info, ps)?.takeUnretainedValue() as? [String: Any],
                  d[kIOPSTypeKey] as? String == kIOPSInternalBatteryType,
                  let cur = (d[kIOPSCurrentCapacityKey] as? NSNumber)?.intValue,
                  let max = (d[kIOPSMaxCapacityKey] as? NSNumber)?.intValue, max > 0 else { continue }
            let pct = Swift.min(100, Swift.max(0, cur * 100 / max))
            let onAC = d[kIOPSPowerSourceStateKey] as? String == kIOPSACPowerValue
            let charging = (d[kIOPSIsChargingKey] as? Bool ?? false) || (onAC && (d[kIOPSIsChargedKey] as? Bool ?? false))
            return Level(pct: pct, charging: charging)
        }
        return nil
    }

    /// Connected Bluetooth / USB accessories (headphones, earbuds, keyboards, mice, speakers, watches),
    /// excluding this Mac's internal battery and AirBridge's own virtual power sources.
    static func readAccessories(excluding ownIds: Set<String>) -> [Accessory] {
        var descriptions: [[String: Any]] = []
        // Accessory power sources (Bluetooth headphones, AirPods, keyboards, mice) live in type 4 on macOS.
        if let blob = _copyPowerSourcesByType(4)?.takeRetainedValue(),
           let list = IOPSCopyPowerSourcesList(blob)?.takeRetainedValue() as? [CFTypeRef] {
            for ps in list {
                if let d = IOPSGetPowerSourceDescription(blob, ps)?.takeUnretainedValue() as? [String: Any] {
                    descriptions.append(d)
                }
            }
        }
        if let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
           let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] {
            for ps in list {
                if let d = IOPSGetPowerSourceDescription(info, ps)?.takeUnretainedValue() as? [String: Any] {
                    descriptions.append(d)
                }
            }
        }
        return parseAccessories(from: descriptions, excluding: ownIds, bluetoothAddresses: connectedBluetoothAddresses())
    }

    /// Maps normalized connected Bluetooth device names to canonical lowercase colon-separated MAC addresses
    /// (e.g. `"98:47:44:ed:65:52"`) so multipoint devices share the exact same ID between Mac and Android.
    static func connectedBluetoothAddresses() -> [String: String] {
        guard let devices = IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice] else { return [:] }
        var map: [String: String] = [:]
        for dev in devices where dev.isConnected() {
            guard let rawName = dev.name?.trimmingCharacters(in: .whitespacesAndNewlines), !rawName.isEmpty,
                  let rawAddr = dev.addressString,
                  let mac = normalizeBluetoothAddress(rawAddr) else { continue }
            map[normalizeName(rawName)] = mac
        }
        return map
    }

    /// Normalizes a hyphen- or colon-separated Bluetooth MAC address (e.g. `"98-47-44-ED-65-52"`) to `"98:47:44:ed:65:52"`.
    static func normalizeBluetoothAddress(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let parts = trimmed.replacingOccurrences(of: "-", with: ":").split(separator: ":")
        guard parts.count == 6, parts.allSatisfy({ $0.count == 2 && $0.allSatisfy(\.isHexDigit) }) else { return nil }
        return parts.joined(separator: ":")
    }

    /// Pure parser/deduplicator over raw IOKit power-source dictionaries.
    static func parseAccessories(
        from descriptions: [[String: Any]],
        excluding ownIds: Set<String>,
        bluetoothAddresses: [String: String] = [:]
    ) -> [Accessory] {
        var seenExact: Set<String> = []
        var byName: [String: Accessory] = [:]

        for d in descriptions {
            if d[kIOPSTypeKey] as? String == kIOPSInternalBatteryType { continue }
            if let present = d[kIOPSIsPresentKey] as? Bool, !present { continue }

            let accId = (d["Accessory Identifier"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !accId.isEmpty, ownIds.contains(accId) { continue }
            if isOwnAirBridgeSource(d) { continue }

            guard let rawName = (d[kIOPSNameKey] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !rawName.isEmpty,
                  let cur = (d[kIOPSCurrentCapacityKey] as? NSNumber)?.intValue,
                  let max = (d[kIOPSMaxCapacityKey] as? NSNumber)?.intValue, max > 0 else { continue }

            let pct = Swift.min(100, Swift.max(0, cur * 100 / max))
            let charging = (d[kIOPSIsChargingKey] as? Bool) ?? false
            let category = (d["Accessory Category"] as? String) ?? ""
            let part = (d["Part Identifier"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

            // Avoid counting the exact same IOKit entry twice when read from both ByType(4) and Info.
            if !accId.isEmpty {
                let exactKey = "\(accId)|\(part.lowercased())|\(rawName.lowercased())"
                if !seenExact.insert(exactKey).inserted { continue }
            }

            let rawNorm = normalizeName(rawName)
            let resolvedMac = bluetoothAddresses[rawNorm].flatMap(normalizeBluetoothAddress)
                ?? normalizeBluetoothAddress(accId)

            let partLower = part.lowercased()
            let displayName: String
            let entryId: String
            if partLower == "case" && !rawName.lowercased().contains("case") {
                displayName = "\(rawName) Case"
                if let mac = resolvedMac {
                    entryId = "bt:\(mac):case"
                } else {
                    entryId = accId.isEmpty ? normalizeName(displayName) : "\(accId):case"
                }
            } else {
                displayName = rawName
                if let mac = resolvedMac {
                    entryId = "bt:\(mac)"
                } else {
                    entryId = accId.isEmpty ? normalizeName(displayName) : accId
                }
            }

            let kind = classifyAccessory(category: category, name: displayName)
            let normKey = normalizeName(displayName)
            if let existing = byName[normKey] {
                // Merge separate Left/Right parts of the same earbuds into one clean entry (lower charge, either charging).
                byName[normKey] = Accessory(
                    id: existing.id,
                    name: existing.name,
                    kind: existing.kind == "accessory" ? kind : existing.kind,
                    pct: Swift.min(existing.pct, pct),
                    charging: existing.charging || charging
                )
            } else {
                byName[normKey] = Accessory(id: entryId, name: displayName, kind: kind, pct: pct, charging: charging)
            }
        }

        return byName.values.sorted {
            let cmp = $0.name.localizedCaseInsensitiveCompare($1.name)
            return cmp != .orderedSame ? cmp == .orderedAscending : $0.id < $1.id
        }
    }

    /// Maps IOKit `"Accessory Category"` and device `"Name"` to a portable accessory kind.
    /// Synced with macOS's native Batteries widget: only Apple AirPods use `"earbuds"`; generic Bluetooth
    /// headsets/buds (e.g. `realme Buds Wireless 3`, category `"Headset"`) classify as `"headphones"`.
    static func classifyAccessory(category: String, name: String) -> String {
        let cat = category.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let n = name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let earbudHint = n.contains("airpods")

        switch cat {
        case "headphones", "headset", "audio battery", "audio battery case":
            return earbudHint ? "earbuds" : "headphones"
        case "watch":
            return "watch"
        case "speaker":
            return "speaker"
        case "keyboard":
            return "keyboard"
        case "mouse", "trackpad":
            return "mouse"
        default:
            if earbudHint { return "earbuds" }
            if ["headphone", "headset", "wh-", "beats", "bose", "sennheiser"].contains(where: { n.contains($0) }) {
                return "headphones"
            }
            if n.contains("watch") { return "watch" }
            if n.contains("speaker") || n.contains("homepod") { return "speaker" }
            if n.contains("keyboard") { return "keyboard" }
            if n.contains("mouse") || n.contains("trackpad") { return "mouse" }
            return "accessory"
        }
    }

    private static func isOwnAirBridgeSource(_ d: [String: Any]) -> Bool {
        guard (d["Accessory Category"] as? String) == DevicePowerSources.category else { return false }
        let vendor = (d["Vendor ID"] as? NSNumber)?.intValue
        let product = (d["Product ID"] as? NSNumber)?.intValue
        if vendor == DevicePowerSources.appleUSBVendor && product == DevicePowerSources.phoneGlyphProduct { return true }
        if vendor == DevicePowerSources.appleVendor, let p = product, DevicePowerSources.ownComputerProducts.contains(p) { return true }
        return false
    }

    private static func normalizeName(_ s: String) -> String {
        s.lowercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private static func accessoryPayload(_ a: Accessory) -> [String: Any] {
        ["id": a.id, "name": a.name, "kind": a.kind, "pct": a.pct, "charging": a.charging]
    }

    static func message(_ level: Level, accessories: [Accessory] = []) -> [String: Any] {
        var m: [String: Any] = ["t": "dev_battery", "pct": level.pct, "charging": level.charging]
        if !accessories.isEmpty {
            m["accessories"] = accessories.map(accessoryPayload)
        }
        return m
    }

    private static func payload(for snap: Snapshot, hadAccessories: Bool) -> [String: Any]? {
        if let level = snap.level {
            return message(level, accessories: snap.accessories)
        }
        if !snap.accessories.isEmpty || hadAccessories {
            return ["t": "dev_battery", "accessories": snap.accessories.map(accessoryPayload)]
        }
        return nil
    }

    /// The set of ready peers changed: new ones that list batteries get the current level & accessories now.
    func peersChanged(_ peers: [PeerInfo]) {
        queue.async { [self] in
            let sinks = peers.filter { $0.caps.contains("battery_sink") }
            sentTo = sentTo.intersection(sinks.map(\.id))
            updateMonitoring(hasSinks: !sinks.isEmpty)
            guard !sinks.isEmpty else { return }

            let snap = currentSnapshot()
            let changed = last != nil && snap != last
            let hadAccessories = !(last?.accessories.isEmpty ?? true)
            guard let msg = Self.payload(for: snap, hadAccessories: hadAccessories) else { return }
            last = snap

            for p in sinks where changed || !sentTo.contains(p.id) {
                if PeerBus.shared.send(to: p.id, msg) { sentTo.insert(p.id) }
            }
        }
    }

    private func currentSnapshot() -> Snapshot {
        let level = Self.read()
        let accessories = Self.readAccessories(excluding: DevicePowerSources.shared.ownIdentifiers())
        return Snapshot(level: level, accessories: accessories)
    }

    private func updateMonitoring(hasSinks: Bool) {
        if !hasSinks {
            timer?.cancel(); timer = nil
            pendingCheck?.cancel(); pendingCheck = nil
            stopNotifications()
            return
        }
        if timer == nil {
            let t = DispatchSource.makeTimerSource(queue: queue)
            t.schedule(deadline: .now() + 30, repeating: 30, leeway: .seconds(5))
            t.setEventHandler { [weak self] in self?.tick() }
            t.resume()
            timer = t
        }
        startNotificationsIfNeeded()
    }

    private func startNotificationsIfNeeded() {
        if powerSourceRunLoopSource == nil {
            let ctx = Unmanaged.passUnretained(self).toOpaque()
            if let src = IOPSNotificationCreateRunLoopSource({ context in
                guard let context else { return }
                let sharer = Unmanaged<MacBatterySharer>.fromOpaque(context).takeUnretainedValue()
                sharer.scheduleCheck()
            }, ctx)?.takeRetainedValue() {
                powerSourceRunLoopSource = src
                nonisolated(unsafe) let sourceRef = src
                DispatchQueue.main.async {
                    CFRunLoopAddSource(CFRunLoopGetMain(), sourceRef, .defaultMode)
                }
            }
        }
        if accessoryNotifyToken == NOTIFY_TOKEN_INVALID {
            var token: Int32 = NOTIFY_TOKEN_INVALID
            let status = notify_register_dispatch("com.apple.system.accpowersources.source", &token, queue) { [weak self] _ in
                self?.scheduleCheck()
            }
            if status == NOTIFY_STATUS_OK {
                accessoryNotifyToken = token
            }
        }
    }

    private func stopNotifications() {
        if let src = powerSourceRunLoopSource {
            powerSourceRunLoopSource = nil
            nonisolated(unsafe) let sourceRef = src
            DispatchQueue.main.async {
                CFRunLoopRemoveSource(CFRunLoopGetMain(), sourceRef, .defaultMode)
            }
        }
        if accessoryNotifyToken != NOTIFY_TOKEN_INVALID {
            notify_cancel(accessoryNotifyToken)
            accessoryNotifyToken = NOTIFY_TOKEN_INVALID
        }
    }

    /// Coalesces bursts of IOKit power-source callbacks (e.g. AirPods connecting multiple parts at once).
    private func scheduleCheck() {
        queue.async { [self] in
            pendingCheck?.cancel()
            let work = DispatchWorkItem { [weak self] in self?.tick() }
            pendingCheck = work
            queue.asyncAfter(deadline: .now() + 0.5, execute: work)
        }
    }

    private func tick() {
        let snap = currentSnapshot()
        guard snap != last else { return }
        let hadAccessories = !(last?.accessories.isEmpty ?? true)
        guard let msg = Self.payload(for: snap, hadAccessories: hadAccessories) else { last = snap; return }
        last = snap
        for p in PeerBus.shared.peers() where p.caps.contains("battery_sink") {
            _ = PeerBus.shared.send(to: p.id, msg)
        }
    }
}

@_silgen_name("IOPSCopyPowerSourcesByType") private func _copyPowerSourcesByType(_ t: Int32) -> Unmanaged<CFTypeRef>?
