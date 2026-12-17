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
    @MainActor private func downloadSource(root:URL,call:([String:Any])async throws->[String:Any])async throws->[String:Any] {
        var page=try await call(["op":"page"])
        if page["needs_key"] as? Bool == true {_ = try await call(["op":"bind"]);page=try await call(["op":"page"])}
        if let file=(page["files"] as? [[String:Any]])?.first(where:{($0["name"] as? String ?? "").hasPrefix("qa-download-source-")}){return file}
        let input=root.appendingPathComponent("qa-download-source-"+UUID().uuidString+".bin")
        try Data((0..<(12*1024*1024)).map{UInt8($0%251)}).write(to:input)
        defer{try? FileManager.default.removeItem(at:input)}
        _ = try await call(["op":"enqueue","sources":[input.path],"folder":NSNull()]);_ = try await call(["op":"run_queue"])
        page=try await call(["op":"page"])
        return try XCTUnwrap((page["files"] as? [[String:Any]])?.first{$0["name"] as? String==input.lastPathComponent})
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
        try journal.begin(server:p.id,request:try DriveCommand.decode(["op":"enqueue","sources":[input.path],"folder":NSNull()]))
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
        let value=await Task.detached{jsonObject(typedDrive(config,request:"{\"op\":\"page\"}",root:root.path))}.value
        let files=try XCTUnwrap(value["files"] as? [[String:Any]])
        let matching=files.filter{$0["name"] as? String==marker["name"]}
        XCTAssertEqual(matching.count,1)
        let file=try XCTUnwrap(matching.first);let output=root.appendingPathComponent("qa-restart-output")
        try? FileManager.default.removeItem(at:output)
        let q=String(decoding:try JSONSerialization.data(withJSONObject:["op":"save","id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"destination":output.path]),as:UTF8.self)
        let downloaded=await Task.detached{jsonObject(typedDrive(config,request:q,root:root.path))}.value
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
            let value=await Task.detached{jsonObject(typedDrive(config,request:q,root:root.path))}.value
            if let error=value["error"] as? String {throw SetupFailure(error)};return value
        }
        if try await call(["op":"page"])["needs_key"] as? Bool==true {_ = try await call(["op":"bind"])}
        let journal=DriveRecoveryStore(root:root);try journal.clear()
        let input=root.appendingPathComponent("imports/"+DriveModel.inputID(p.id)+"/ios-network-"+UUID().uuidString+".bin")
        try FileManager.default.createDirectory(at:input.deletingLastPathComponent(),withIntermediateDirectories:true)
        let expected=Data((0..<(12*1024*1024)).map{UInt8($0%251)});try expected.write(to:input)
        model.run(try DriveCommand.decode(["op":"enqueue","sources":[input.path],"folder":NSNull()]),label:"QA transfer")
        let deadline=Date(timeIntervalSinceNow:180);var dropped=false
        while model.busy && Date()<deadline {
            let progress=model.snapshot?.state == .running ? model.snapshot?.progress:nil
            if !dropped && (progress?.done ?? 0)>65536 {try drop();dropped=true}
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
    @MainActor func testDownloadRecoversAfterDisconnect() async throws {
        let f=try fixture();let p=try profile(f);let model=DriveModel.shared
        let root=Shared.container.appendingPathComponent("drive-v1");let journal=DriveRecoveryStore(root:root)
        try journal.clear();model.server=p.id
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        func call(_ request:[String:Any]) async throws -> [String:Any] {
            let json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let result=await Task.detached{jsonObject(typedDrive(config,request:json,root:root.path))}.value
            XCTAssertNil(result["error"],String(describing:result));return result
        }
        if try await call(["op":"page"])["needs_key"] as? Bool == true {_ = try await call(["op":"bind"])}
        _ = try await call(["op":"discard_downloads"])
        let input=root.appendingPathComponent("qa-download-source-"+UUID().uuidString+".bin")
        let expected=Data((0..<(12*1024*1024)).map{UInt8($0%251)});try expected.write(to:input)
        let extra=root.appendingPathComponent("qa-extra-"+UUID().uuidString+".txt");try Data("extra".utf8).write(to:extra)
        _ = try await call(["op":"enqueue","sources":[input.path,extra.path],"folder":NSNull()]);_ = try await call(["op":"run_queue"])
        let page=try await call(["op":"page"])
        let files=try XCTUnwrap(page["files"] as? [[String:Any]])
        let file=try XCTUnwrap(files.first{$0["name"] as? String==input.lastPathComponent})
        let small=try XCTUnwrap(files.first{$0["name"] as? String==extra.lastPathComponent})
        try FileManager.default.removeItem(at:input);try FileManager.default.removeItem(at:extra)
        model.run(try DriveCommand.decode(["op":"enqueue_downloads","files":[["id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"name":input.lastPathComponent],["id":try XCTUnwrap(small["id"]),"expected":try XCTUnwrap(small["expected"]),"name":extra.lastPathComponent]]]),label:"QA download")
        let deadline=Date(timeIntervalSinceNow:180);var dropped=false
        while model.busy && Date()<deadline {
            let progress=model.snapshot?.state == .running ? model.snapshot?.progress:nil
            if !dropped && (progress?.done ?? 0)>65536 {try drop();dropped=true}
            try await Task.sleep(nanoseconds:100_000_000)
        }
        XCTAssertTrue(dropped);XCTAssertFalse(model.busy,model.message);XCTAssertNil(journal.read(),model.message)
        let result=try await call(["op":"page"])
        let downloads=try XCTUnwrap(result["downloads"] as? [String:Any]);let rows=try XCTUnwrap(downloads["entries"] as? [[String:Any]])
        XCTAssertEqual(rows.count,2);
        XCTAssertEqual(try Data(contentsOf:URL(fileURLWithPath:XCTUnwrap(rows.last?["destination"] as? String))),Data("extra".utf8));XCTAssertEqual(rows.first?["done"] as? Bool,true)
        let path=try XCTUnwrap(rows.first?["destination"] as? String)
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:URL(fileURLWithPath:path))),SHA256.hash(data:expected))
    }
    @MainActor func testSystemSuspensionKeepsAutomaticRecovery() async throws {
        let p=try profile(fixture());let model=DriveModel.shared;model.server=p.id
        let root=Shared.container.appendingPathComponent("drive-v1");let journal=DriveRecoveryStore(root:root);try journal.clear()
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        func call(_ request:[String:Any]) async throws -> [String:Any] {
            let json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let value=await Task.detached{jsonObject(typedDrive(config,request:json,root:root.path))}.value
            if let error=value["error"] as? String{throw SetupFailure(error)};return value
        }
        let file=try await downloadSource(root:root,call:call)
        _ = try await call(["op":"discard_downloads"])
        model.run(try DriveCommand.decode(["op":"enqueue_downloads","files":[["id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"name":try XCTUnwrap(file["name"])]]]),label:"QA suspend")
        let deadline=Date(timeIntervalSinceNow:180);var suspended=false
        while model.busy && Date()<deadline {
            if !suspended && (model.snapshot?.state == .running ? model.snapshot?.progress.done ?? 0:0)>65536 {model.suspendForSystem();suspended=true}
            try await Task.sleep(nanoseconds:100_000_000)
        }
        XCTAssertTrue(suspended);XCTAssertFalse(model.busy);XCTAssertEqual(journal.read()?.enabled,true)
        model.recover()
        while model.busy && Date()<deadline {try await Task.sleep(nanoseconds:100_000_000)}
        XCTAssertFalse(model.busy,model.message);XCTAssertNil(journal.read(),model.message)
        let result=try await call(["op":"page"]);let downloads=try XCTUnwrap(result["downloads"] as? [String:Any]);let entries=try XCTUnwrap(downloads["entries"] as? [[String:Any]])
        let output=URL(fileURLWithPath:try XCTUnwrap(entries.first?["destination"] as? String))
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:output)),SHA256.hash(data:Data((0..<(12*1024*1024)).map{UInt8($0%251)})))
    }
    @MainActor func testStageDownloadForRestart() async throws {
        let f=try fixture()
        guard f["download_restart"] as? String=="stage" else{throw XCTSkip("Download restart stage not requested")}
        let p=try profile(f);let root=Shared.container.appendingPathComponent("drive-v1")
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        func call(_ request:[String:Any]) async throws -> [String:Any] {
            let json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let value=await Task.detached{jsonObject(typedDrive(config,request:json,root:root.path))}.value
            if let error=value["error"] as? String{throw SetupFailure(error)};return value
        }
        let file=try await downloadSource(root:root,call:call)
        _ = try await call(["op":"discard_downloads"])
        let request:[String:Any]=["op":"enqueue_downloads","files":[["id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"name":try XCTUnwrap(file["name"])]]]
        let journal=DriveRecoveryStore(root:root);try journal.clear();try journal.begin(server:p.id,request:try DriveCommand.decode(request))
    }
    @MainActor func testVerifyDownloadRestart() async throws {
        let f=try fixture()
        guard f["download_restart"] as? String=="verify" else{throw XCTSkip("Download restart verification not requested")}
        let root=Shared.container.appendingPathComponent("drive-v1");let model=DriveModel.shared;model.recover()
        let deadline=Date(timeIntervalSinceNow:180)
        while model.busy && Date()<deadline{try await Task.sleep(nanoseconds:200_000_000)}
        XCTAssertNil(DriveRecoveryStore(root:root).read(),model.message)
        let p=try XCTUnwrap(Shared.profiles.first{$0.id==model.server})
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        let page=await Task.detached{jsonObject(typedDrive(config,request:"{\"op\":\"page\"}",root:root.path))}.value
        let downloads=try XCTUnwrap(page["downloads"] as? [String:Any]);let rows=try XCTUnwrap(downloads["entries"] as? [[String:Any]])
        XCTAssertEqual(rows.count,1);XCTAssertEqual(rows.first?["done"] as? Bool,true)
        let output=URL(fileURLWithPath:try XCTUnwrap(rows.first?["destination"] as? String))
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:output)),SHA256.hash(data:Data((0..<(12*1024*1024)).map{UInt8($0%251)})))
    }
    @MainActor func testDownloadPauseRequiresManualResume() async throws {
        let f=try fixture();let p=try profile(f);let model=DriveModel.shared;model.server=p.id
        let root=Shared.container.appendingPathComponent("drive-v1");let journal=DriveRecoveryStore(root:root);try journal.clear()
        let config=try p.settings.rustConfig(keyPath:Shared.keyURL(for:p).path)
        func call(_ request:[String:Any]) async throws -> [String:Any] {
            let json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let value=await Task.detached{jsonObject(typedDrive(config,request:json,root:root.path))}.value
            if let error=value["error"] as? String{throw SetupFailure(error)};return value
        }
        let file=try await downloadSource(root:root,call:call)
        _ = try await call(["op":"discard_downloads"])
        model.run(try DriveCommand.decode(["op":"enqueue_downloads","files":[["id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"name":try XCTUnwrap(file["name"])]]]),label:"QA pause")
        let deadline=Date(timeIntervalSinceNow:180);var paused=false
        while model.busy && Date()<deadline {
            if !paused && (model.snapshot?.state == .running ? model.snapshot?.progress.done ?? 0:0)>65536 {model.cancel();paused=true}
            try await Task.sleep(nanoseconds:100_000_000)
        }
        XCTAssertTrue(paused);XCTAssertFalse(model.busy);XCTAssertEqual(journal.read()?.enabled,false)
        model.recover();try await Task.sleep(nanoseconds:1_000_000_000);XCTAssertFalse(model.busy)
        model.recover(manual:true)
        while model.busy && Date()<deadline {try await Task.sleep(nanoseconds:100_000_000)}
        XCTAssertFalse(model.busy,model.message);XCTAssertNil(journal.read(),model.message)
        let result=try await call(["op":"page"]);let downloads=try XCTUnwrap(result["downloads"] as? [String:Any]);let entries=try XCTUnwrap(downloads["entries"] as? [[String:Any]])
        XCTAssertEqual(entries.count,1);XCTAssertEqual(entries.first?["done"] as? Bool,true)
        let output=URL(fileURLWithPath:try XCTUnwrap(entries.first?["destination"] as? String))
        XCTAssertEqual(SHA256.hash(data:try Data(contentsOf:output)),SHA256.hash(data:Data((0..<(12*1024*1024)).map{UInt8($0%251)})))
    }
}
