import XCTest
@testable import SecretTunnel

final class DnsAndKeyUnlockTests:XCTestCase {
    func testAdGuardPresetUsesVerifiedDotAndSelectedDomainDns() throws {
        let policy=DnsPolicy.adGuard
        let json=try policy.json()
        XCTAssertEqual(json["resolver"] as? String,"94.140.14.14")
        XCTAssertEqual(json["domains"] as? String,"selected")
        XCTAssertEqual((json["tls"] as? [String:Any])?["server_name"] as? String,"dns.adguard-dns.com")
        XCTAssertEqual((json["tls"] as? [String:Any])?["port"] as? Int,853)
        XCTAssertEqual(try JSONDecoder().decode(DnsPolicy.self,from:JSONEncoder().encode(policy)),policy)
        XCTAssertEqual(DnsPolicy().resolver,"1.1.1.1")
        XCTAssertNil(DnsPolicy().tls)
    }
    func testOlderSettingsKeepPlainDnsAndNewPolicyValidatesWithoutResolution() throws {
        let settings=try JSONDecoder().decode(TunnelSettings.self,from:Data(#"{"host":"server.example","port":22,"user":"user","hostKeySHA256":"","socksPort":10808}"#.utf8))
        XCTAssertNil(settings.dns)
        var dns=DnsPolicy();XCTAssertNil(try dns.json()["tls"])
        dns.domains="selected";dns.tls = .init(server_name:"one.one.one.one")
        XCTAssertEqual((try dns.json()["tls"] as? [String:Any])?["port"] as? Int,853)
        dns.domains="system";XCTAssertThrowsError(try dns.json())
        dns.domains="selected";dns.resolver="resolver.example";XCTAssertThrowsError(try dns.json())
        dns.resolver="1.1.1.1";dns.tls?.server_name="https://dns.example";XCTAssertThrowsError(try dns.json())
    }
    func testNativeIdentityStateAndEphemeralProviderHandoff() throws {
        guard let source=ProcessInfo.processInfo.environment["SSH_KEY_TEST_FIXTURE"],!source.isEmpty else {throw XCTSkip("Supply a generated encrypted fixture")}
        let file=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data(contentsOf:URL(fileURLWithPath:source)).write(to:file,options:.completeFileProtection)
        defer {SSHKeyAccess.endSession();try? FileManager.default.removeItem(at:file)}
        let original=try Data(contentsOf:file);let state=jsonObject(RustCore.keyState(file.path))
        XCTAssertTrue(state["encrypted"] as? Bool == true)
        XCTAssertThrowsError(try SSHKeyAccess.unlock(path:file.path,phrase:"wrong"))
        _=try SSHKeyAccess.unlock(path:file.path,phrase:"dot-fixture-only")
        let config="{\"key_path\":\"\(file.path)\",\"ssh_jumps\":[]}"
        let options=try SSHKeyAccess.providerOptions(config:config)
        let fingerprint=try XCTUnwrap(state["fingerprint"] as? String)
        _=RustCore.keyForget(fingerprint)
        XCTAssertThrowsError(try SSHKeyAccess.unlockProvider(config:config,options:[:]))
        try SSHKeyAccess.unlockProvider(config:config,options:options)
        XCTAssertTrue(jsonObject(RustCore.keyState(file.path))["unlocked"] as? Bool == true)
        XCTAssertTrue(try Data(contentsOf:file)==original)
        let copy=file.appendingPathExtension("copy")
        defer {try? FileManager.default.removeItem(at:copy)}
        var differentBytes=original;differentBytes.append(10);try differentBytes.write(to:copy)
        _=try SSHKeyAccess.unlock(path:copy.path,phrase:"dot-fixture-only")
        try SSHKeyAccess.forget(path:file.path)
        XCTAssertThrowsError(try SSHKeyAccess.providerOptions(config:"{\"key_path\":\"\(copy.path)\"}"))
        SSHKeyAccess.endSession()
        XCTAssertFalse(jsonObject(RustCore.keyState(file.path))["unlocked"] as? Bool ?? true)
        XCTAssertThrowsError(try SSHKeyAccess.providerOptions(config:config))
    }
}
