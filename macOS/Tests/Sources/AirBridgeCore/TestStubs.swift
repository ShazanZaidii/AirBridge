import Foundation
import Network
import CoreGraphics

// What the tested files use from parts of the app that need a running app (sockets, the injector): just enough to build.

/// The two WebSocket helpers Transport.swift uses (the real ones are in Net/WebSocket.swift).
enum WebSocket {
    static func tcpParameters() -> NWParameters { NWParameters(tls: nil, tcp: NWProtocolTCP.Options()) }
    static func hostString(_ host: NWEndpoint.Host) -> String { "\(host)" }
}

/// The `Msg` readers from Input/Injector.swift that DragCarry.swift uses.
nonisolated enum Msg {
    static func num(_ v: Any?) -> Double? {
        switch v {
        case let d as Double: return d
        case let i as Int: return Double(i)
        case let n as NSNumber: return n.doubleValue
        case let f as Float: return Double(f)
        case let c as CGFloat: return Double(c)
        default: return nil
        }
    }
    static func int(_ v: Any?) -> Int? { num(v).map { Int($0) } }
    static func round(_ v: Double, _ places: Double = 100) -> Double { (v * places).rounded() / places }
}

/// The tests read English: tr without its lists and settings (Language/Words.swift).
nonisolated func tr(_ english: String, _ with: Any?...) -> String {
    var s = english
    for (i, v) in with.enumerated() { s = s.replacingOccurrences(of: "{\(i)}", with: v.map { "\($0)" } ?? "") }
    return s
}

/// Minimal notice sink used by PhoneUnlocker in tests (the real one lives in AppModel.swift).
@MainActor final class AppModel {
    static let shared = AppModel()
    var lastNotice: String?
    func notice(_ text: String) { lastNotice = text }
}
