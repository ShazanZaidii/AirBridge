import XCTest
@testable import AirBridgeCore

/// One computer rings (protocol.md §13.5): what the Mac claims, and when it rings once the phone has picked.
final class RingPickTests: XCTestCase {
    func testClaimFromTheMacsState() {
        let c = RingPick.claim(wants: true, macIdle: 1.25, macAvailable: true, proximity: .near)
        XCTAssertEqual(c, .init(wants: true, inputMs: 1250, near: true))
        let locked = RingPick.claim(wants: false, macIdle: 1, macAvailable: false, proximity: .far)
        XCTAssertNil(locked.inputMs, "no input time while locked")
        XCTAssertFalse(locked.near)
    }

    func testClaimIsResentOnlyWhenThePickCouldChange() {
        let a = RingPick.claim(wants: true, macIdle: 2, macAvailable: true, proximity: .far)
        let b = RingPick.claim(wants: true, macIdle: 3, macAvailable: true, proximity: .far)
        XCTAssertEqual(a.key, b.key, "a second more of idle time changes nothing")
        let idle = RingPick.claim(wants: true, macIdle: 12, macAvailable: true, proximity: .far)
        XCTAssertNotEqual(a.key, idle.key, "crossing 10 s does")
        XCTAssertNotEqual(a.key, RingPick.claim(wants: true, macIdle: 2, macAvailable: true, proximity: .near).key)
        XCTAssertNotEqual(a.key, RingPick.claim(wants: false, macIdle: 2, macAvailable: true, proximity: .far).key)
    }

    func testRingsOnlyWhenPicked() {
        XCTAssertFalse(RingPick.ringsHere(wants: true, phonePicks: true, picked: nil), "waits for the phone")
        XCTAssertTrue(RingPick.ringsHere(wants: true, phonePicks: true, picked: true))
        XCTAssertFalse(RingPick.ringsHere(wants: true, phonePicks: true, picked: false), "another computer rings")
        XCTAssertFalse(RingPick.ringsHere(wants: false, phonePicks: true, picked: true), "picked but in Focus / phone in use")
        XCTAssertTrue(RingPick.ringsHere(wants: true, phonePicks: false, picked: nil), "an older phone: decides alone")
    }
}
