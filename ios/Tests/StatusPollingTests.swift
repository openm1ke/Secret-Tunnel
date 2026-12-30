import XCTest
@testable import SecretTunnel

final class StatusPollingTests: XCTestCase {
    func testBackgroundInvalidatesPendingReplyAndResumePollsImmediately() throws {
        var polling = StatusPolling()
        XCTAssertNil(polling.begin(at: 0))
        polling.setEnabled(true)
        let old = try XCTUnwrap(polling.begin(at: 1))
        polling.setEnabled(false)
        XCTAssertNil(polling.begin(at: 20))
        polling.setEnabled(true)
        let current = try XCTUnwrap(polling.begin(at: 20))
        XCTAssertFalse(polling.finish(old))
        XCTAssertNil(polling.begin(at: 21))
        XCTAssertTrue(polling.finish(current))
    }

    func testMissingReplyExpiresAfterThreeIntervals() throws {
        var polling = StatusPolling()
        polling.setEnabled(true)
        let old = try XCTUnwrap(polling.begin(at: 0))
        XCTAssertNil(polling.begin(at: 1.5))
        XCTAssertNil(polling.begin(at: 3))
        let retry = try XCTUnwrap(polling.begin(at: 4.5))
        XCTAssertFalse(polling.finish(old))
        XCTAssertTrue(polling.finish(retry))
        XCTAssertNotNil(polling.begin(at: 6))
    }
}
