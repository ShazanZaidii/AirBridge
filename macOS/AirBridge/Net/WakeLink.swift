import CoreBluetooth
import CryptoKit
import Foundation

/// Waking an iPhone (docs/protocol.md §17). iOS suspends AirBridge soon after it leaves the screen, and its connection
/// with it. This Mac offers a tiny Bluetooth service the iPhone stays subscribed to; when something is waiting for the
/// iPhone, one byte on it makes iOS start AirBridge for a few seconds, which connects over Wi-Fi as usual and collects
/// it. Nothing but that byte and two hashed ids ever goes over Bluetooth.
///
/// Runs only while an iPhone is paired. All state on `queue`.
nonisolated final class WakeLink: NSObject, CBPeripheralManagerDelegate, @unchecked Sendable {
    static let shared = WakeLink()

    static let service = CBUUID(string: "A17B0017-6E0B-4B52-9C1E-5D2A61B0E001")
    /// Read: who this computer is (`tag`). 
    static let hostChar = CBUUID(string: "A17B0017-6E0B-4B52-9C1E-5D2A61B0E002")
    /// Written by the iPhone: who it is (`tag`).
    static let phoneChar = CBUUID(string: "A17B0017-6E0B-4B52-9C1E-5D2A61B0E003")
    /// Notify: something is waiting.
    static let wakeChar = CBUUID(string: "A17B0017-6E0B-4B52-9C1E-5D2A61B0E004")

    /// A device id as it goes over Bluetooth: enough to recognise a paired device, useless to anyone else.
    static func tag(_ id: String) -> Data { Data(SHA256.hash(data: Data("airbridge-wake|\(id)".utf8)).prefix(16)) }

    private let queue = DispatchQueue(label: "com.shazan.airbridge.wake")
    private var manager: CBPeripheralManager?
    private var wake: CBMutableCharacteristic?
    private var phones: [UUID: String] = [:]          // central → paired device id
    private var listening: [UUID: CBCentral] = [:]
    private var connected: Set<String> = []
    private var lastWake: [String: Date] = [:]
    private var counter: UInt8 = 0

    // What waits for an iPhone that isn't connected.
    private var clip: [String: Data] = [:]
    private var files: [String: [(urls: [URL], cleanup: (() -> Void)?)]] = [:]

    private static func iPhones() -> [String] { PeerStore.shared.all().filter { $0.plat == "ios" }.map(\.id) }

    /// Starts, or stops, as iPhones are paired and forgotten (any thread).
    func refresh() {
        queue.async { [self] in
            if Self.iPhones().isEmpty {
                manager?.stopAdvertising(); manager?.removeAllServices(); manager = nil
                phones = [:]; listening = [:]
            } else if manager == nil {
                manager = CBPeripheralManager(delegate: self, queue: queue, options: [CBPeripheralManagerOptionShowPowerAlertKey: false])
            }
        }
    }

    func peersChanged(_ peers: [PeerInfo]) {
        let now = Set(peers.filter { $0.platform == "ios" }.map(\.id))
        refresh()
        queue.async { [self] in
            let fresh = now.subtracting(connected)
            connected = now
            for id in fresh { deliver(id) }
        }
    }

    /// iPhones that are out of sight over Wi-Fi but can be woken.
    func reachable() -> Set<String> { queue.sync { Set(listening.keys.compactMap { phones[$0] }).subtracting(connected) } }

    // MARK: Things to hand over (any thread)

    /// The newest copied text, for every iPhone that isn't connected. Only the last one counts.
    func holdClip(_ msg: Data) {
        queue.async { [self] in
            for id in Self.iPhones() where !connected.contains(id) && !PeerStore.shared.isClipboardOff(id) {
                clip[id] = msg
                ring(id)
            }
        }
    }

    func holdFiles(_ urls: [URL], for id: String, cleanup: (() -> Void)?) {
        queue.async { [self] in
            if connected.contains(id) { PeerManager.shared.sendFiles(urls, to: id, cleanup: cleanup); return }
            files[id, default: []].append((urls, cleanup))
            ring(id)
        }
    }

    /// A notification this iPhone would want to know about.
    func notification() { queue.async { [self] in for id in Self.iPhones() where !connected.contains(id) { ring(id) } } }

    // MARK: queue

    private func ring(_ id: String) {
        guard let wake, let manager else { return }
        // iOS gives each wake a few seconds; more often than this adds nothing.
        if let l = lastWake[id], Date().timeIntervalSince(l) < 5 {
            queue.asyncAfter(deadline: .now() + 5) { [weak self] in
                guard let self, !self.connected.contains(id), self.clip[id] != nil || self.files[id] != nil else { return }
                self.ring(id)
            }
            return
        }
        let who = listening.filter { phones[$0.key] == id }.map(\.value)
        guard !who.isEmpty else { return }
        lastWake[id] = Date()
        counter &+= 1
        manager.updateValue(Data([counter]), for: wake, onSubscribedCentrals: who)
    }

    private func deliver(_ id: String) {
        // A moment after connecting: the iPhone first says what it takes and asks for notifications.
        queue.asyncAfter(deadline: .now() + 0.3) { [self] in
            guard connected.contains(id) else { return }
            if let c = clip.removeValue(forKey: id), !PeerStore.shared.isClipboardOff(id), let m = Proto.decode(c) {
                PeerManager.shared.send(to: id, m)
            }
            for f in files.removeValue(forKey: id) ?? [] { PeerManager.shared.sendFiles(f.urls, to: id, cleanup: f.cleanup) }
        }
    }

    // MARK: Bluetooth

    func peripheralManagerDidUpdateState(_ p: CBPeripheralManager) {
        guard p.state == .poweredOn else { listening = [:]; return }
        let host = CBMutableCharacteristic(type: Self.hostChar, properties: .read, value: Self.tag(Identity.id), permissions: .readable)
        let phone = CBMutableCharacteristic(type: Self.phoneChar, properties: .write, value: nil, permissions: .writeable)
        let w = CBMutableCharacteristic(type: Self.wakeChar, properties: .notify, value: nil, permissions: .readable)
        wake = w
        let s = CBMutableService(type: Self.service, primary: true)
        s.characteristics = [host, phone, w]
        p.removeAllServices()
        p.add(s)
    }

    func peripheralManager(_ p: CBPeripheralManager, didAdd service: CBService, error: Error?) {
        if let error { NSLog("[AirBridge] wake link: %@", error.localizedDescription); return }
        p.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [Self.service]])
    }

    func peripheralManager(_ p: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]) {
        for r in requests where r.characteristic.uuid == Self.phoneChar {
            if let v = r.value, let id = Self.iPhones().first(where: { Self.tag($0) == v }) { phones[r.central.identifier] = id }
        }
        if let first = requests.first { p.respond(to: first, withResult: .success) }
    }

    func peripheralManager(_ p: CBPeripheralManager, central: CBCentral, didSubscribeTo c: CBCharacteristic) {
        listening[central.identifier] = central
        NSLog("[AirBridge] wake link: an iPhone is listening")
        // Something was copied while it was out of range.
        if let id = phones[central.identifier], clip[id] != nil || files[id] != nil { ring(id) }
    }

    func peripheralManager(_ p: CBPeripheralManager, central: CBCentral, didUnsubscribeFrom c: CBCharacteristic) { listening[central.identifier] = nil }
}
