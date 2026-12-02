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
}
