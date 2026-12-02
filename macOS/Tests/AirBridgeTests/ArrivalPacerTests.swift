import XCTest
@testable import AirBridgeCore

/// Smooth playback of a shown phone screen: bursts are spread one refresh apart, a backlog catches up.
final class ArrivalPacerTests: XCTestCase {
    let f = 1.0 / 60

    func testABurstIsSpreadOneRefreshApart() {
        var p = ArrivalPacer()
        let a = p.showAt(arrival: 1.0)
        let b = p.showAt(arrival: 1.0 + 0.001) // two frames arrived together
        let c = p.showAt(arrival: 1.0 + 0.002)
        XCTAssertGreaterThanOrEqual(b - a, f * 0.89)
        XCTAssertGreaterThanOrEqual(c - b, f * 0.89)
    }

    func testEvenArrivalsAreShownPromptly() {
        var p = ArrivalPacer()
        for i in 0..<10 {
            let arrival = 2.0 + Double(i) * f
            let t = p.showAt(arrival: arrival)
            XCTAssertLessThan(t - arrival, f, "never more than a frame late when nothing is bunched")
        }
    }

    func testABacklogCatchesUp() {
        var p = ArrivalPacer()
        var t = 0.0
        for _ in 0..<20 { t = p.showAt(arrival: 3.0) } // 20 frames at once
        XCTAssertLessThan(t - 3.0, f * 4, "a big burst doesn't build seconds of delay")
    }
}
