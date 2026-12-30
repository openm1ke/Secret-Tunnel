import XCTest
@testable import SecretTunnel

final class StatusPollingTests: XCTestCase {
    func testCountersSkipDiagnosticsAndKeepFullStatusForErrors() throws {
        func sample(_ phase: CorePhase) -> CoreStatus {
            CoreStatus(snapshot: CoreSnapshot(version: 1, revision: 1, generation: 1,
                                             phase: phase, rx: 5_000_000_000, tx: 123),
                       details: ["logs": Array(repeating: "test log entry", count: 80)])
        }
        let reply = try XCTUnwrap(TunnelApi.trafficReply(for: TunnelApi.trafficRequest) { sample(.connected) })
        let counters = try XCTUnwrap(JSONSerialization.jsonObject(with: reply) as? [String: Int64])
        XCTAssertEqual(counters, ["rx": 5_000_000_000, "tx": 123])
        XCTAssertNil(TunnelApi.trafficReply(for: TunnelApi.trafficRequest) { sample(.failed) })
        XCTAssertNil(TunnelApi.trafficReply(for: Data("status".utf8)) {
            XCTFail("Diagnostic request should skip the monitor call")
            return sample(.connected)
        })
    }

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
