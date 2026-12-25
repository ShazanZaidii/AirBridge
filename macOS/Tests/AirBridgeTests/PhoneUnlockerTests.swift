import XCTest
import LocalAuthentication
@testable import AirBridgeCore

@MainActor
final class PhoneUnlockerTests: XCTestCase {
    private final class MockTransport: PeerTransport {
        var sent: [(String, [String: Any])] = []
        var list: [PeerInfo] = []
        func send(to peerId: String, _ msg: [String: Any]) -> Bool {
            sent.append((peerId, msg))
            return true
        }
        func broadcast(_ msg: [String: Any]) {}
        func sendBinary(to peerId: String, _ frame: Data) -> Bool { true }
        func peers() -> [PeerInfo] { list }
    }

    override func setUp() {
        super.setUp()
        UserDefaults.standard.set(true, forKey: PhoneUnlocker.crossKey)
        ControlGate.shared.controlling = nil
    }

    override func tearDown() {
        ControlGate.shared.controlling = nil
        PeerBus.shared.transport = nil
        super.tearDown()
    }

    func testPendingCrossOfferTriggersOnWakingUnlockStateEvenIfCursorLeft() async {
        let transport = MockTransport()
        PeerBus.shared.transport = transport
        let unlocker = PhoneUnlocker()
        var clock = Date(timeIntervalSince1970: 1_000)
        unlocker.now = { clock }
        unlocker.availabilityCheck = { true }

        var promptReasons: [String] = []
        unlocker.evaluateBiometry = { _, reason, reply in
            promptReasons.append(reason)
            reply(true, nil)
        }

        // Phone screen was OFF with stale locked=false state when user crosses onto it.
        unlocker.handleMessage(from: "phone-1", type: "unlock_state", [
            "locked": false, "allowed": true, "enrolled": true, "ready": true, "what": "off",
        ])
        ControlGate.shared.controlling = nil // simulate cursor nudged back before wake completes

        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        XCTAssertTrue(promptReasons.isEmpty, "Should queue pendingCrossOffer instead of prompting while stale unlocked")

        // 350 ms later the phone wakes and sends fresh unlock_state(locked=true, ready=true, what="screen").
        clock = clock.addingTimeInterval(0.35)
        unlocker.handleMessage(from: "phone-1", type: "unlock_state", [
            "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen",
        ])

        XCTAssertEqual(promptReasons, ["unlock Pixel 9"], "Pending cross offer should immediately prompt Touch ID on wake")

        // Allow async Task in unlock() to send unlock_request.
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(transport.sent.count, 1)
        XCTAssertEqual(transport.sent.first?.0, "phone-1")
        XCTAssertEqual(transport.sent.first?.1["t"] as? String, "unlock_request")
    }

    func testPendingCrossOfferExpiresAfterWindow() {
        let unlocker = PhoneUnlocker()
        var clock = Date(timeIntervalSince1970: 2_000)
        unlocker.now = { clock }
        unlocker.availabilityCheck = { true }

        var prompts = 0
        unlocker.evaluateBiometry = { _, _, reply in
            prompts += 1
            reply(false, LAError(.systemCancel))
        }

        // Cross while phone has no known unlock_state yet.
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        XCTAssertEqual(prompts, 0)

        // Unlock state arrives after 3.5s window with cursor no longer on phone -> must not prompt.
        clock = clock.addingTimeInterval(PhoneUnlocker.pendingCrossWindow + 0.5)
        ControlGate.shared.controlling = nil
        unlocker.handleMessage(from: "phone-1", type: "unlock_state", [
            "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen",
        ])
        XCTAssertEqual(prompts, 0)
    }

    func testPendingCrossOfferClearedOnDisconnect() {
        let unlocker = PhoneUnlocker()
        var clock = Date(timeIntervalSince1970: 3_000)
        unlocker.now = { clock }
        unlocker.availabilityCheck = { true }

        var prompts = 0
        unlocker.evaluateBiometry = { _, _, reply in
            prompts += 1
            reply(false, LAError(.systemCancel))
        }

        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        unlocker.prunePeers(keeping: [])

        clock = clock.addingTimeInterval(0.3)
        unlocker.handleMessage(from: "phone-1", type: "unlock_state", [
            "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen",
        ])
        XCTAssertEqual(prompts, 0, "Pending cross offer must be cleared when peer disconnects")
    }

    func testSystemCancelAndAppCancelDoNotBlockImmediateRetry() async {
        XCTAssertEqual(PhoneUnlocker.touchIDOutcome(LAError(.systemCancel)), .systemCancelled)
        XCTAssertEqual(PhoneUnlocker.touchIDOutcome(LAError(.appCancel)), .systemCancelled)
        XCTAssertEqual(PhoneUnlocker.touchIDOutcome(LAError(.userCancel)), .cancelled)
        XCTAssertEqual(PhoneUnlocker.touchIDOutcome(LAError(.userFallback)), .cancelled)
        XCTAssertNil(PhoneUnlocker.text(.systemCancelled, phone: "Pixel 9"))

        let unlocker = PhoneUnlocker()
        var clock = Date(timeIntervalSince1970: 4_000)
        unlocker.now = { clock }
        unlocker.availabilityCheck = { true }

        unlocker.handleMessage(from: "phone-1", type: "unlock_state", [
            "locked": true, "allowed": true, "enrolled": true, "ready": true, "what": "screen",
        ])

        var attempts = 0
        var nextError: LAError.Code = .systemCancel
        unlocker.evaluateBiometry = { _, _, reply in
            attempts += 1
            reply(false, LAError(nextError))
        }

        // First attempt fails with .systemCancel -> no 4s cooldown.
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(attempts, 1)

        // Immediate retry (0.1s later) with .appCancel -> still allowed, no cooldown.
        clock = clock.addingTimeInterval(0.1)
        nextError = .appCancel
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(attempts, 2)

        // Next attempt fails with .userCancel -> imposes 4s cooldown.
        clock = clock.addingTimeInterval(0.1)
        nextError = .userCancel
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(attempts, 3)

        // Retry 1s after userCancel -> blocked by cooldown.
        clock = clock.addingTimeInterval(1.0)
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(attempts, 3, "User cancel should block retry within 4 seconds")

        // Retry 4.1s after userCancel -> allowed again.
        clock = clock.addingTimeInterval(3.1)
        unlocker.offerOnCross(peerId: "phone-1", name: "Pixel 9")
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(attempts, 4)
    }

    func testShouldOfferInPlace() {
        let unlocked = PhoneUnlocker.PhoneLock(locked: false, allowed: true, enrolled: true, ready: true, what: nil)
        let screenOff = PhoneUnlocker.PhoneLock(locked: true, allowed: true, enrolled: true, ready: true, what: "off")
        let screenOn = PhoneUnlocker.PhoneLock(locked: true, allowed: true, enrolled: true, ready: true, what: "screen")
        let appLock = PhoneUnlocker.PhoneLock(locked: true, allowed: true, enrolled: true, ready: true, what: "app")

        XCTAssertFalse(PhoneUnlocker.shouldOfferInPlace(old: unlocked, new: screenOff, cursorOnIt: true))
        XCTAssertTrue(PhoneUnlocker.shouldOfferInPlace(old: screenOff, new: screenOn, cursorOnIt: true))
        XCTAssertTrue(PhoneUnlocker.shouldOfferInPlace(old: screenOn, new: appLock, cursorOnIt: true))
        XCTAssertFalse(PhoneUnlocker.shouldOfferInPlace(old: screenOn, new: screenOn, cursorOnIt: true))
        XCTAssertFalse(PhoneUnlocker.shouldOfferInPlace(old: screenOff, new: screenOn, cursorOnIt: false))
    }
}
