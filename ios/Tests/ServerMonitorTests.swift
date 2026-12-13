import XCTest
@testable import SecretTunnel

final class ServerMonitorTests:XCTestCase {
    func testPinnedSshSnapshotWithoutServerAgent()throws{
        guard let source=Bundle(for:Self.self).url(forResource:"DriveFixture.local",withExtension:"json") else {
            throw XCTSkip("Disposable monitor SSH fixture not supplied")
        }
        var config=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        XCTAssertEqual(config["host"] as? String,"127.0.0.1")
        XCTAssertTrue((config["user"] as? String ?? "").hasPrefix("stmonitorqa"))
        let dir=FileManager.default.temporaryDirectory.appendingPathComponent("monitor-qa-"+UUID().uuidString,isDirectory:true)
        try FileManager.default.createDirectory(at:dir,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        defer{try? FileManager.default.removeItem(at:dir)}
        let key=dir.appendingPathComponent("key")
        let bytes=try XCTUnwrap(config.removeValue(forKey:"private_key") as? String).data(using:.utf8)!
        try bytes.write(to:key,options:.atomic);try FileManager.default.setAttributes([.posixPermissions:0o600],ofItemAtPath:key.path)
        config["key_path"]=key.path
        func call(_ value:[String:Any])throws->[String:Any]{
            let json=String(decoding:try JSONSerialization.data(withJSONObject:value),as:UTF8.self)
            return jsonObject(RustCore.serverMonitor(json))
        }
        let result=try call(config)
        XCTAssertNil(result["error"])
        XCTAssertEqual(result["schema"] as? Int,1)
        XCTAssertGreaterThan((result["memory_total"] as? NSNumber)?.int64Value ?? 0,0)
        XCTAssertEqual(result["ssh"] as? String,"active")
        XCTAssertTrue(result["agent_version"] is NSNull)
        XCTAssertEqual((result["updates"] as? [String:Any])?["status"] as? String,"not_requested")
        var wrong=config;wrong["host_key_sha256"]="SHA256:"+String(repeating:"A",count:43)
        XCTAssertNotNil(try call(wrong)["error"])
        let settings=TunnelSettings(host:"127.0.0.1",port:try XCTUnwrap(config["port"] as? Int),
            user:try XCTUnwrap(config["user"] as? String),hostKeySHA256:try XCTUnwrap(config["host_key_sha256"] as? String))
        try Shared.addProfile(settings,key:bytes,name:"Monitor QA")
    }
}

