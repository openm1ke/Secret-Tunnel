import XCTest
@testable import SecretTunnel

final class MobileOverviewTests: XCTestCase {
    @MainActor func testEveryLayerUsesTheSameArtboard() {
        for layer in [TunnelLandscape.day, TunnelLandscape.night, TunnelLandscape.light] {
            XCTAssertEqual(layer.size.width, 1600)
            XCTAssertEqual(layer.size.height, 656)
        }
    }

    func testRatesRequireFreshCountersFromTheSameSession() throws {
        let start = (time: 5.0, rx: Int64(9_000), tx: Int64(4_000))
        XCTAssertNil(TrafficSample.measure(previous: nil, time: 6, rx: 30, tx: 30))
        XCTAssertNil(TrafficSample.measure(previous: start, time: 6, rx: 10, tx: 4_080))
        XCTAssertNil(TrafficSample.measure(previous: start, time: 6, rx: 9_220, tx: 10))
        XCTAssertNil(TrafficSample.measure(previous: start, time: 5, rx: 9_220, tx: 4_080))
        XCTAssertNil(TrafficSample.measure(previous: start, time: 34, rx: 9_220, tx: 4_080))
        let reading = try XCTUnwrap(TrafficSample.measure(previous: start, time: 7, rx: 9_220, tx: 4_080))
        XCTAssertEqual(reading.down, 110)
        XCTAssertEqual(reading.up, 40)
        let idle = try XCTUnwrap(TrafficSample.measure(previous: start, time: 7, rx: 9_000, tx: 4_000))
        XCTAssertEqual(idle.down, 0)
        XCTAssertEqual(idle.up, 0)
    }
}
