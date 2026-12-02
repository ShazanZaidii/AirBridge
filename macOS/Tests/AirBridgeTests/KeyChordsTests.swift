import XCTest
@testable import AirBridgeCore

/// Keys typed on one system reaching another computer's screen (KeyChords): shortcuts keep their meaning.
final class KeyChordsTests: XCTestCase {
    typealias K = KeyChords
    let c = 0x06, v = 0x19

    private func run(_ m: inout KeyChords, _ steps: [(Int, Bool)]) -> [HIDKey] {
        steps.flatMap { m.key($0.0, down: $0.1) }
    }
    private func d(_ h: Int) -> HIDKey { HIDKey(hid: h, down: true) }
    private func u(_ h: Int) -> HIDKey { HIDKey(hid: h, down: false) }

    func testMacCommandCopiesWithCtrlOnAPC() {
        var m = KeyChords(from: "macos", to: "linux", style: .home)!
        XCTAssertEqual(run(&m, [(K.lGui, true), (c, true), (c, false), (v, true), (v, false), (K.lGui, false)]),
                       [d(K.lCtrl), d(c), u(c), d(v), u(v), u(K.lCtrl)])
        XCTAssertTrue(m.down.isEmpty)
    }

    func testCommandTabHoldsAltSoTheSwitcherStaysOpen() {
        var m = KeyChords(from: "macos", to: "windows", style: .home)!
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.tab, true), (K.tab, false), (K.tab, true), (K.tab, false), (K.lGui, false)]),
                       [d(K.lAlt), d(K.tab), u(K.tab), d(K.tab), u(K.tab), u(K.lAlt)])
    }

    func testCommandAloneAndCommandSpaceOpenStart() {
        var m = KeyChords(from: "macos", to: "windows", style: .home)!
        XCTAssertEqual(run(&m, [(K.rGui, true), (K.rGui, false)]), [d(K.lGui), u(K.lGui)])
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.space, true), (K.space, false), (K.lGui, false)]), [d(K.lGui), u(K.lGui)],
                       "⌘Space taps Super once, and ⌘ coming up doesn't tap it again")
    }

    func testCommandQClosesAndArrowsJump() {
        var m = KeyChords(from: "macos", to: "linux", style: .home)!
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.q, true), (K.q, false), (K.lGui, false)]), [d(K.lAlt), d(K.f4), u(K.f4), u(K.lAlt)])
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.left, true), (K.left, false), (K.lGui, false)]), [d(K.home), u(K.home)])
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.down, true), (K.down, false), (K.lGui, false)]), [d(K.lCtrl), d(K.end), u(K.end), u(K.lCtrl)])
    }

    func testSwitchingChordsWhileCommandIsHeld() {
        var m = KeyChords(from: "macos", to: "linux", style: .home)!
        XCTAssertEqual(run(&m, [(K.lGui, true), (c, true), (c, false), (K.tab, true), (K.tab, false), (K.lGui, false)]),
                       [d(K.lCtrl), d(c), u(c), u(K.lCtrl), d(K.lAlt), d(K.tab), u(K.tab), u(K.lAlt)])
    }

    func testShiftAndCtrlPassThrough() {
        var m = KeyChords(from: "macos", to: "linux", style: .home)!
        XCTAssertEqual(run(&m, [(K.lCtrl, true), (c, true), (c, false), (K.lCtrl, false)]), [d(K.lCtrl), d(c), u(c), u(K.lCtrl)],
                       "⌃C stays Ctrl+C (stops a program in a terminal)")
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.lShift, true), (K.tab, true), (K.tab, false), (K.lShift, false), (K.lGui, false)]),
                       [d(K.lShift), d(K.lAlt), d(K.tab), u(K.tab), u(K.lShift), u(K.lAlt)])
        XCTAssertEqual(run(&m, [(c, true), (c, true), (c, false)]), [d(c), d(c), u(c)], "auto-repeat")
    }

    func testPCKeysOnAMac() {
        var m = KeyChords(from: "windows", to: "macos", style: .home)!
        XCTAssertEqual(run(&m, [(K.lCtrl, true), (c, true), (c, false), (K.lCtrl, false)]), [d(K.lGui), d(c), u(c), u(K.lGui)])
        XCTAssertEqual(run(&m, [(K.lCtrl, true), (K.tab, true), (K.tab, false), (K.lCtrl, false)]), [d(K.lCtrl), d(K.tab), u(K.tab), u(K.lCtrl)])
        XCTAssertEqual(run(&m, [(K.lAlt, true), (K.tab, true), (K.tab, false), (K.lAlt, false)]), [d(K.lGui), d(K.tab), u(K.tab), u(K.lGui)])
        XCTAssertEqual(run(&m, [(K.lAlt, true), (K.f4, true), (K.f4, false), (K.lAlt, false)]), [d(K.lGui), d(K.q), u(K.q), u(K.lGui)])
        XCTAssertEqual(run(&m, [(K.lGui, true), (K.lGui, false)]), [d(K.lGui), d(K.space), u(K.space), u(K.lGui)], "Win alone: Spotlight")
    }

    func testKeysAsPrintedAndSameSystemNeedNoMapping() {
        XCTAssertNil(KeyChords(from: "macos", to: "linux", style: .printed))
        XCTAssertNil(KeyChords(from: "macos", to: "macos", style: .home))
        XCTAssertNil(KeyChords(from: "windows", to: "linux", style: .home))
    }

    func testWindowShortcutsAndReleaseAll() {
        var m = KeyChords(from: "macos", to: "linux", style: .home)!
        _ = m.key(K.lGui, down: true)
        m.consumeModifiers() // ⌘W closed the window here
        XCTAssertEqual(m.key(K.lGui, down: false), [], "no Super tap after a shortcut this Mac used")
        _ = run(&m, [(K.lGui, true), (c, true)])
        XCTAssertEqual(m.releaseAll(), [u(c), u(K.lCtrl)].sorted { $0.hid < $1.hid })
        XCTAssertEqual(m.mods, 0)
    }

    func testGuideRows() {
        XCTAssertTrue(KeyGuide.rows(from: "macos", to: "windows", style: .home).contains { $0.there.contains("Start menu") })
        XCTAssertTrue(KeyGuide.rows(from: "macos", to: "linux", style: .printed).contains { $0.here == "⌘" && $0.there == "Super key" })
    }
}
