import XCTest
@testable import SecretTunnel

final class HevEngineTests: XCTestCase {
    func testNativeReaderReadyAndCleanRestart() throws {
        let log = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: log) }
        let config = TunnelNetworkPolicy.hevConfiguration(socksPort: 1080, logPath: log.path)
        for _ in 0..<2 {
            var pair: [Int32] = [-1,-1]
            XCTAssertEqual(socketpair(AF_UNIX, SOCK_DGRAM, 0, &pair), 0)
            defer { close(pair[0]); close(pair[1]) }
            let engine = HevEngine()
            XCTAssertFalse(engine.running)
            try engine.start(fd: pair[0], config: config) { _ in XCTFail("unexpected exit") }
            XCTAssertTrue(engine.running)
            XCTAssertTrue(engine.stop())
            XCTAssertFalse(engine.running)
        }
    }

    func testBadConfigurationCannotPublishReady() {
        let engine = HevEngine()
        XCTAssertThrowsError(try engine.start(fd: -1, config: "invalid: [") { _ in XCTFail() })
        XCTAssertFalse(engine.running)
        XCTAssertTrue(engine.stop())
    }
}
