import XCTest
@testable import SecretTunnel

final class ReleaseTrustTests: XCTestCase {
    func testNativeVerifierRejectsTamperedEvidenceAndWrongVersion() throws {
        let bundle = Bundle(for: Self.self)
        let sums = try String(contentsOf: XCTUnwrap(bundle.url(forResource: "SHA256SUMS", withExtension: "txt")), encoding: .utf8)
        let signature = try String(contentsOf: XCTUnwrap(bundle.url(forResource: "SHA256SUMS.txt", withExtension: "sig")), encoding: .utf8)
        XCTAssertNotNil(jsonObject(RustCore.verifyRelease(sums, signature: signature, version: "0.0.0"))["digests"])
        XCTAssertNotNil(jsonObject(RustCore.verifyRelease(sums + "tampered", signature: signature, version: "0.0.0"))["error"])
        XCTAssertNotNil(jsonObject(RustCore.verifyRelease(sums, signature: signature, version: "0.0.1"))["error"])
    }
}
