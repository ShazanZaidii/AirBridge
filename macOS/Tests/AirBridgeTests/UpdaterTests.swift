import XCTest
@testable import AirBridgeCore

@MainActor
final class UpdaterTests: XCTestCase {
    func testCanCheckAlwaysTrueAndCurrentVersionAvailable() {
        // Even in DEBUG test builds, manual "Check for updates" must remain available.
        XCTAssertTrue(Updater.shared.canCheck)
        XCTAssertFalse(Updater.shared.currentVersion.isEmpty)
    }

    func testVersionComparison() {
        XCTAssertTrue(UpdateList.isNewer("3.6.5", "3.6.4"))
        XCTAssertTrue(UpdateList.isNewer("3.7.0", "3.6.4"))
        XCTAssertFalse(UpdateList.isNewer("3.6.4", "3.6.4"))
        XCTAssertFalse(UpdateList.isNewer("3.6.3", "3.6.4"))
    }
}
