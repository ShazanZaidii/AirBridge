import Foundation
import Security

/// A paired peer as persisted in the Keychain.
nonisolated struct StoredPeer: Equatable, Sendable {
    let id: String
    var name: String
    var plat: String
    /// The device's hardware fingerprint (`hello.hw`): the same physical device under an older install shares it.
    var hw: String? = nil
    /// Whether clipboard sync is disabled for this device.
    var clipboardOff: Bool = false
    /// When this device was last seen connected.
    var lastSeen: Date? = nil
}

/// Long-term peer keys (§3.3). Keychain generic passwords:
/// service `com.shazan.AirBridge.peers`, account = peer id, data = raw 32-byte K,
/// generic attribute = JSON `{"name":..,"plat":..}`, label = "AirBridge – <name>".
nonisolated final class PeerStore: @unchecked Sendable {
    static let shared = PeerStore()
    private static let service = "com.shazan.AirBridge.peers"

    private let lock = NSLock()
    private var peers: [String: StoredPeer] = [:]
    private var keys: [String: Data] = [:]
    private var loaded = false

    private func loadIfNeeded() {
        guard !loaded else { return }
        loaded = true
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: PeerStore.service,
            kSecMatchLimit as String: kSecMatchLimitAll,
            kSecReturnAttributes as String: true,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess,
              let items = out as? [[String: Any]] else { return }
        let now = Date()
        for item in items {
            guard let id = item[kSecAttrAccount as String] as? String else { continue }
            var name = "Unknown", plat = ""
            var hw: String?
            var clipboardOff = false
            var lastSeen: Date?
            if let g = item[kSecAttrGeneric as String] as? Data,
               let meta = try? JSONSerialization.jsonObject(with: g) as? [String: Any] {
                if let n = meta["name"] as? String { name = n }
                if let p = meta["plat"] as? String { plat = p }
                if let h = meta["hw"] as? String, !h.isEmpty { hw = h }
                if let b = meta["clipboardOff"] as? Bool {
                    clipboardOff = b
                } else if let s = meta["clipboardOff"] as? String {
                    clipboardOff = (s == "1" || s.lowercased() == "true")
                } else if let n = meta["clipboardOff"] as? NSNumber {
                    clipboardOff = n.boolValue
                }
                if let s = meta["lastSeen"] as? String, let t = Double(s) {
                    lastSeen = Date(timeIntervalSince1970: t)
                } else if let n = meta["lastSeen"] as? NSNumber {
                    lastSeen = Date(timeIntervalSince1970: n.doubleValue)
                }
            }
            var needsMigration = false
            if lastSeen == nil {
                // First migration for entries saved before lastSeen existed: start from now so existing devices aren't wiped.
                lastSeen = now
                needsMigration = true
            }
            let peer = StoredPeer(id: id, name: name, plat: plat, hw: hw, clipboardOff: clipboardOff, lastSeen: lastSeen)
            peers[id] = peer
            if needsMigration {
                SecItemUpdate(baseQuery(id) as CFDictionary, [kSecAttrGeneric as String: meta(peer)] as CFDictionary)
            }
        }
    }

    /// Forces a fresh read from the Keychain (e.g. when an extension wakes after the main app changed settings).
    func reload() {
        lock.lock(); defer { lock.unlock() }
        loaded = false
        peers.removeAll()
        keys.removeAll()
        loadIfNeeded()
    }

    func all() -> [StoredPeer] {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        return peers.values.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    func peer(_ id: String) -> StoredPeer? {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        return peers[id]
    }

    func hasKey(_ id: String) -> Bool { peer(id) != nil }

    func isClipboardOff(_ id: String) -> Bool {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        return peers[id]?.clipboardOff ?? false
    }

    func key(_ id: String) -> Data? {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        guard peers[id] != nil else { return nil }
        if let k = keys[id] { return k }
        var q = baseQuery(id)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let k = out as? Data else { return nil }
        keys[id] = k
        return k
    }

    func save(id: String, key: Data, name: String, plat: String, hw: String? = nil) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        let existing = peers[id]
        let peer = StoredPeer(id: id, name: name, plat: plat, hw: hw ?? existing?.hw,
                              clipboardOff: existing?.clipboardOff ?? false, lastSeen: Date())
        SecItemDelete(baseQuery(id) as CFDictionary)
        var add = baseQuery(id)
        add[kSecValueData as String] = key
        add[kSecAttrGeneric as String] = meta(peer)
        add[kSecAttrLabel as String] = "AirBridge – \(name)"
        // Readable after the first unlock, so a session woken in the background can still authenticate.
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(add as CFDictionary, nil)
        if status != errSecSuccess { NSLog("AirBridge: Keychain save failed (\(status))") }
        peers[id] = peer
        keys[id] = key
    }

    func rename(id: String, name: String) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        guard var p = peers[id], p.name != name else { return }
        p.name = name
        peers[id] = p
        let attrs: [String: Any] = [
            kSecAttrGeneric as String: meta(p),
            kSecAttrLabel as String: "AirBridge – \(name)",
        ]
        SecItemUpdate(baseQuery(id) as CFDictionary, attrs as CFDictionary)
    }

    /// Remember the fingerprint of an already paired device (older entries have none).
    func setHw(id: String, hw: String) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        guard var p = peers[id], p.hw != hw else { return }
        p.hw = hw
        peers[id] = p
        SecItemUpdate(baseQuery(id) as CFDictionary, [kSecAttrGeneric as String: meta(p)] as CFDictionary)
    }

    func setClipboardOff(_ off: Bool, for id: String) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        guard var p = peers[id], p.clipboardOff != off else { return }
        p.clipboardOff = off
        peers[id] = p
        SecItemUpdate(baseQuery(id) as CFDictionary, [kSecAttrGeneric as String: meta(p)] as CFDictionary)
    }

    func touchLastSeen(_ id: String, at: Date = Date()) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        guard var p = peers[id] else { return }
        p.lastSeen = at
        peers[id] = p
        SecItemUpdate(baseQuery(id) as CFDictionary, [kSecAttrGeneric as String: meta(p)] as CFDictionary)
    }

    func delete(_ id: String) {
        lock.lock(); defer { lock.unlock() }
        loadIfNeeded()
        SecItemDelete(baseQuery(id) as CFDictionary)
        peers[id] = nil
        keys[id] = nil
    }

    private func baseQuery(_ id: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: PeerStore.service,
         kSecAttrAccount as String: id]
    }

    private func meta(_ p: StoredPeer) -> Data {
        var m = ["name": p.name, "plat": p.plat]
        if let hw = p.hw, !hw.isEmpty { m["hw"] = hw }
        if p.clipboardOff { m["clipboardOff"] = "1" }
        if let lastSeen = p.lastSeen { m["lastSeen"] = String(Int64(lastSeen.timeIntervalSince1970)) }
        return (try? JSONSerialization.data(withJSONObject: m)) ?? Data()
    }
}

nonisolated enum PairingDebug {
    /// Test hook: `AIRBRIDGE_DEBUG_AUTO_ACCEPT=1` confirms mode-`confirm` pairings without showing a prompt. Never set in
    /// normal use.
    static let autoAccept = ProcessInfo.processInfo.environment["AIRBRIDGE_DEBUG_AUTO_ACCEPT"] == "1"
}
