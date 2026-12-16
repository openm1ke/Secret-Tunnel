import XCTest
import CryptoKit
import Darwin
@testable import SecretTunnel

final class DriveNetworkRecoveryTests:XCTestCase {
    private func fixture()throws->[String:Any] {
        guard let source=Bundle(for:Self.self).url(forResource:"DriveFixture.local",withExtension:"json") else{throw XCTSkip("Disposable local recovery fixture not provided")}
        let value=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        XCTAssertEqual(value["host"] as? String,"127.0.0.1")
        XCTAssertTrue((value["user"] as? String ?? "").hasPrefix("stdriveqa"));return value
    }
    @MainActor private func profile(_ fixture:[String:Any])throws->SavedServerProfile {
        let settings=TunnelSettings(host:"127.0.0.1",port:try XCTUnwrap(fixture["port"] as? Int),user:try XCTUnwrap(fixture["user"] as? String),hostKeySHA256:try XCTUnwrap(fixture["host_key_sha256"] as? String))
        try Shared.addProfile(settings,key:Data(try XCTUnwrap(fixture["private_key"] as? String).utf8),name:"QA Recovery")
        return try XCTUnwrap(Shared.selectedProfile)
    }
    private func drop()throws {
        let fd=socket(AF_INET,SOCK_STREAM,0);defer{close(fd)}
        var addr=sockaddr_in();addr.sin_len=UInt8(MemoryLayout<sockaddr_in>.size);addr.sin_family=sa_family_t(AF_INET);addr.sin_port=UInt16(32023).bigEndian;addr.sin_addr.s_addr=inet_addr("127.0.0.1")
        let rc=withUnsafePointer(to:&addr){$0.withMemoryRebound(to:sockaddr.self,capacity:1){connect(fd,$0,socklen_t(MemoryLayout<sockaddr_in>.size))}}
        XCTAssertEqual(rc,0)
        _="drop\n".withCString{write(fd,$0,5)}
        var reply=[UInt8](repeating:0,count:3);_ = read(fd,&reply,3)
    }
    @MainActor func testStageForProcessRestart() async throws {
        let config=try fixture()
        guard config["restart_phase"] as? String=="stage" else {throw XCTSkip("Host-orchestrated restart stage not requested")}
        let p=try profile(config);let root=Shared.container.appendingPathComponent("drive-v1")
        let journal=DriveRecoveryStore(root:root);try journal.clear()
        let name="ios-restart-"+UUID().uuidString+".bin"
        let input=root.appendingPathComponent("imports/"+DriveModel.inputID(p.id)+"/"+name)
        try FileManager.default.createDirectory(at:input.deletingLastPathComponent(),withIntermediateDirectories:true)
        try Data((0..<(16*1024*1024)).map{UInt8($0%251)}).write(to:input)
        try journal.begin(server:p.id,request:["op":"enqueue","sources":[input.path],"folder":NSNull()])
        try JSONSerialization.data(withJSONObject:["profile":p.id,"name":name]).write(to:Shared.container.appendingPathComponent("qa-restart.json"))
    }
    @MainActor func testVerifyProcessRestart() async throws {
        let fixtureConfig=try fixture()
        guard fixtureConfig["restart_phase"] as? String=="verify" else {throw XCTSkip("Host-orchestrated restart verification not requested")}
        let marker=try XCTUnwrap(try JSONSerialization.jsonObject(with:Data(contentsOf:Shared.container.appendingPathComponent("qa-restart.json"))) as? [String:String])
        let p=try XCTUnwrap(Shared.profiles.first{$0.id==marker["profile"]})
        let model=DriveModel.shared;model.recover()
        let deadline=Date(timeIntervalSinceNow:180)
        while model.busy && Date()<deadline {try await Task.sleep(nanoseconds:200_000_000)}
        let root=Shared.container.appendingPathComponent("drive-v1")
        XCTAssertFalse(model.busy);XCTAssertNil(DriveRecoveryStore(root:root).read(),model.message)
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        let value=await Task.detached{jsonObject(RustCore.drive(config,request:"{\"op\":\"page\"}",root:root.path))}.value
        let files=try XCTUnwrap(value["files"] as? [[String:Any]])
        let matching=files.filter{$0["name"] as? String==marker["name"]}
        XCTAssertEqual(matching.count,1)
        let file=try XCTUnwrap(matching.first);let output=root.appendingPathComponent("qa-restart-output")
        try? FileManager.default.removeItem(at:output)
        let q=String(decoding:try JSONSerialization.data(withJSONObject:["op":"save","id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"destination":output.path]),as:UTF8.self)
        let downloaded=await Task.detached{jsonObject(RustCore.drive(config,request:q,root:root.path))}.value
        XCTAssertNil(downloaded["error"])
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:output)),SHA256.hash(data:Data((0..<(16*1024*1024)).map{UInt8($0%251)})))
        try FileManager.default.removeItem(at:output)
    }
    @MainActor func testTransferSurvivesDisconnect() async throws {
        let p=try profile(fixture());let model=DriveModel.shared;model.server=p.id
        let root=Shared.container.appendingPathComponent("drive-v1")
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        func call(_ request:[String:Any])async throws->[String:Any] {
            let q=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let value=await Task.detached{jsonObject(RustCore.drive(config,request:q,root:root.path))}.value
            if let error=value["error"] as? String {throw SetupFailure(error)};return value
        }
        if try await call(["op":"page"])["needs_key"] as? Bool==true {_ = try await call(["op":"bind"])}
        let journal=DriveRecoveryStore(root:root);try journal.clear()
        let input=root.appendingPathComponent("imports/"+DriveModel.inputID(p.id)+"/ios-network-"+UUID().uuidString+".bin")
        try FileManager.default.createDirectory(at:input.deletingLastPathComponent(),withIntermediateDirectories:true)
        let expected=Data((0..<(12*1024*1024)).map{UInt8($0%251)});try expected.write(to:input)
        model.run(["op":"enqueue","sources":[input.path],"folder":NSNull()],label:"QA transfer")
        let deadline=Date(timeIntervalSinceNow:180);var dropped=false
        while model.busy && Date()<deadline {
            let progress=jsonObject(RustCore.driveProgress())
            if !dropped && ((progress["done"] as? NSNumber)?.int64Value ?? 0)>65536 {try drop();dropped=true}
            try await Task.sleep(nanoseconds:100_000_000)
        }
        XCTAssertTrue(dropped);XCTAssertFalse(model.busy,model.message);XCTAssertNil(journal.read(),model.message)
        let page=try await call(["op":"page"])
        let files=try XCTUnwrap(page["files"] as? [[String:Any]])
        let matching=files.filter{$0["name"] as? String==input.lastPathComponent}
        XCTAssertEqual(matching.count,1)
        let file=try XCTUnwrap(matching.first);let output=root.appendingPathComponent("qa-download-"+UUID().uuidString)
        _=try await call(["op":"save","id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"destination":output.path])
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:output)),SHA256.hash(data:expected));try FileManager.default.removeItem(at:output)
    }
}
