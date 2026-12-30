import XCTest
@testable import SecretTunnel

private final class RecoveryClock {
    private let lock=NSLock();private var value:UInt64=0
    func set(_ next:UInt64){lock.lock();value=next;lock.unlock()}
    func read()->UInt64{lock.lock();defer{lock.unlock()};return value}
}
private final class ProviderRuntimeStub:ProviderTunnelRuntime {
    private let lock=NSLock()
    private var running=false,engine=false
    private var events=[String]()
    var beforeEngine:(()->Void)?
    private var checks=0
    func statusCount()->Int {lock.lock();defer{lock.unlock()};return checks}
    var hasExitEvents=false
    var deferNetwork=false
    var onStart:(()->Void)?
    var onCancel:(()->Void)?
    var startErrors=[DriveFailure?]()
    var allowEngineStop=true
    private var network:[((Error?)->Void)]=[]
    func record(_ event:String){lock.lock();events.append(event);lock.unlock()}
    func trace()->[String]{lock.lock();defer{lock.unlock()};return events}
    func disconnected(){lock.lock();running=false;lock.unlock()}
    func engineExited(){lock.lock();engine=false;lock.unlock()}
    func prepare()throws{record("prepare")}
    func startSsh(initial:Bool)throws {
        record(initial ? "start.initial":"start.retry");onStart?()
        lock.lock();let error:DriveFailure?=startErrors.isEmpty ? nil:startErrors.removeFirst();running=error==nil;lock.unlock();if let error {throw error}
    }
    func configureNetwork(_ completion:@escaping(Error?)->Void){
        record("configure");lock.lock();let deferred=deferNetwork
        if deferred {network.append(completion)};lock.unlock();if !deferred {completion(nil)}
    }
    func pendingNetwork()->Int{lock.lock();defer{lock.unlock()};return network.count}
    func completeNetwork(){lock.lock();let next=network.removeFirst();lock.unlock();next(nil)}
    func startEngine()throws{beforeEngine?();record("engine.start");lock.lock();engine=true;lock.unlock()}
    func engineRunning()->Bool{lock.lock();defer{lock.unlock()};return engine}
    func status()throws->CoreStatus {
        lock.lock();checks+=1;let active=running;lock.unlock()
        return CoreStatus(snapshot:CoreSnapshot(version:1,revision:0,generation:0,phase:active ? .connected:.failed,rx:0,tx:0),details:[:])
    }
    func stopSsh(){record("ssh.stop");lock.lock();running=false;lock.unlock();onCancel?()}
    func stopEngine()->Bool{record("engine.stop");lock.lock();defer{lock.unlock()};if allowEngineStop {engine=false};return allowEngineStop}
    func releaseKeys(){record("keys.release")}
}

final class ProviderRecoveryLoopTests:XCTestCase {
    private func start(_ loop:ProviderRecoveryLoop)async {
        let done=expectation(description:"start");loop.start{error in XCTAssertNil(error);done.fulfill()}
        await fulfillment(of:[done],timeout:5)
    }
    private func stop(_ loop:ProviderRecoveryLoop)async {
        let done=expectation(description:"stop");loop.stop{done.fulfill()};await fulfillment(of:[done],timeout:5)
    }
    private func check(_ loop:ProviderRecoveryLoop)async {
        let done=expectation(description:"check");loop.check{done.fulfill()};await fulfillment(of:[done],timeout:5)
    }
    func testExitEventsReduceIdleChecksAndRestartReaderImmediately()async throws {
        let subscribed=ProviderRuntimeStub(),fallback=ProviderRuntimeStub()
        subscribed.hasExitEvents=true
        let now={DispatchTime.now().uptimeNanoseconds/1_000_000}
        let loop=ProviderRecoveryLoop(runtime:subscribed,now:now)
        let backup=ProviderRecoveryLoop(runtime:fallback,now:now)
        await start(loop)
        await start(backup)
        try await Task.sleep(nanoseconds:2_250_000_000)
        let checks=subscribed.statusCount()
        let fallbackChecks=fallback.statusCount()
        print("Idle checks: subscribed=\(checks), fallback=\(fallbackChecks)")
        XCTAssertEqual(checks,0)
        XCTAssertGreaterThanOrEqual(fallbackChecks,1)
        let restart=expectation(description:"reader restart")
        subscribed.beforeEngine={restart.fulfill()}
        subscribed.engineExited()
        loop.coreChanged()
        await fulfillment(of:[restart],timeout:1)
        await stop(loop)
        await stop(backup)
    }
    func testOfflineWaitResumesOnPathNotification()async throws {
        let runtime=ProviderRuntimeStub()
        let offline=expectation(description:"waiting for path")
        let online=expectation(description:"restored on path change")
        var waits=0
        let loop=ProviderRecoveryLoop(runtime:runtime,now:{DispatchTime.now().uptimeNanoseconds/1_000_000}) { state in
            if state["phase"] as? String == "waiting_network" {
                waits += 1
                if waits == 1 {offline.fulfill()}
            } else if waits > 0 && state["phase"] as? String == "connected" {
                online.fulfill()
            }
        }
        await start(loop)
        loop.networkChanged(online:false,identity:"offline")
        await fulfillment(of:[offline],timeout:3)
        loop.networkChanged(online:false,identity:"offline")
        try await Task.sleep(nanoseconds:2_250_000_000)
        loop.networkChanged(online:true,identity:"mobile")
        await fulfillment(of:[online],timeout:3)
        await stop(loop)
        XCTAssertEqual(waits,1)
        XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,1)
    }
    func testTransientInitialSshFailureRetriesWithoutReunlockingKeys()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock();runtime.startErrors=[DriveFailure(.timeout,"permission denied"),nil]
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        let started=expectation(description:"initial retry ready")
        loop.start{error in XCTAssertNil(error);started.fulfill()}
        await check(loop);XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,1)
        clock.set(1000);await check(loop);await fulfillment(of:[started],timeout:5)
        XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,2)
        XCTAssertEqual(runtime.trace().filter{$0=="prepare"}.count,1);await stop(loop)
    }
    func testInitialRetryWaitsForWakeAndRunsOnlyOnce()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        runtime.startErrors=[DriveFailure(.timeout,"temporary"),nil]
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        let done=expectation(description:"ready after wake")
        loop.start{error in XCTAssertNil(error);done.fulfill()}
        await check(loop)
        loop.sleep();clock.set(1001);await check(loop)
        XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,1)
        XCTAssertFalse(runtime.engineRunning())
        loop.wake();loop.wake();await check(loop)
        await fulfillment(of:[done],timeout:3)
        XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,2)
        XCTAssertEqual(runtime.trace().filter{$0=="engine.start"}.count,1)
        await stop(loop)
    }
    func testStopDuringSleepingRetryCancelsPendingStart()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        runtime.startErrors=[DriveFailure(.timeout,"temporary")]
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        let cancelled=expectation(description:"cancelled")
        loop.start{error in XCTAssertNotNil(error);cancelled.fulfill()}
        await check(loop);loop.sleep();clock.set(1001);await check(loop)
        await stop(loop);loop.wake();await check(loop)
        await fulfillment(of:[cancelled],timeout:3)
        XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,1)
    }
    func testWakeReschedulesInitialLaunchAfterNetworkCallbackInSleep()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        runtime.deferNetwork=true
        let loop=ProviderRecoveryLoop(runtime:runtime,now:clock.read)
        let done=expectation(description:"automatic start resumed")
        loop.start{error in XCTAssertNil(error);done.fulfill()}
        await check(loop)
        loop.sleep();runtime.completeNetwork();await check(loop)
        XCTAssertFalse(runtime.engineRunning())
        runtime.deferNetwork=false
        loop.wake()
        await fulfillment(of:[done],timeout:3)
        XCTAssertEqual(runtime.trace().filter{$0=="engine.start"}.count,1)
        await stop(loop)
    }
    func testInitialRetryBudgetIsBoundedAndTerminalFailureStopsImmediately()async {
        for (error,count) in [(DriveFailure(.timeout,"permission denied"),3),(DriveFailure(.sshAuthentication,"network timeout"),1)] {
            let runtime=ProviderRuntimeStub(),clock=RecoveryClock();runtime.startErrors=Array(repeating:error,count:4)
            let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
            let failed=expectation(description:"initial failure")
            loop.start{error in XCTAssertNotNil(error);failed.fulfill()}
            await check(loop);clock.set(1000);await check(loop);clock.set(3000);await check(loop)
            await fulfillment(of:[failed],timeout:5)
            XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,count)
            XCTAssertFalse(runtime.trace().contains("engine.start"));XCTAssertEqual(loop.snapshot()["phase"] as? String,"failed")
        }
    }
    func testRealPolicyBackoffRecoversWithoutDiscardingTheProvider()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);runtime.disconnected();runtime.startErrors=[DriveFailure(.timeout,"network timeout"),nil]
        await check(loop);XCTAssertEqual(loop.snapshot()["phase"] as? String,"retrying")
        clock.set(999);await check(loop);XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,1)
        clock.set(1000);await check(loop);XCTAssertEqual(loop.snapshot()["phase"] as? String,"connected")
        XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,2)
        XCTAssertFalse(runtime.trace().contains("keys.release"));await stop(loop)
    }
    func testEngineFailureDoesNotReconnectHealthySsh()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);runtime.engineExited();await check(loop)
        XCTAssertFalse(runtime.trace().contains("start.retry"))
        XCTAssertEqual(runtime.trace().filter{$0=="engine.start"}.count,2);await stop(loop)
    }
    func testLongSleepRestartsSshAndEngineOnceWithoutReunlockingKeys()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);loop.sleep();clock.set(28_800_000);await check(loop)
        XCTAssertFalse(runtime.trace().contains("start.retry"));loop.wake();await check(loop)
        XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,1)
        XCTAssertEqual(runtime.trace().filter{$0=="engine.start"}.count,2)
        XCTAssertEqual(runtime.trace().filter{$0=="prepare"}.count,1)
        await check(loop);XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,1);await stop(loop)
    }
    func testOfflineAndNetworkChangeKeepTunnelConfigurationAndRecover()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);loop.networkChanged(online:true,identity:"wifi")
        loop.networkChanged(online:false,identity:"offline");await check(loop)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"waiting_network")
        XCTAssertFalse(runtime.trace().contains("start.retry"));clock.set(1000)
        loop.networkChanged(online:true,identity:"mobile");await check(loop)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"connected")
        XCTAssertEqual(runtime.trace().filter{$0=="configure"}.count,1);await stop(loop)
    }
    func testTerminalAuthFailureStaysLatchedAcrossWakeAndNetworkChange()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);runtime.disconnected();runtime.startErrors=[DriveFailure(.sshAuthentication,"network timeout")]
        await check(loop);XCTAssertEqual(loop.snapshot()["needs_user"] as? Bool,true)
        loop.networkChanged(online:true,identity:"wifi");loop.networkChanged(online:true,identity:"mobile")
        clock.set(1_000_000);loop.wake();await check(loop)
        XCTAssertEqual(runtime.trace().filter{$0=="start.retry"}.count,1);await stop(loop)
    }
    func testStopCancelsBlockingStartupBeforeAStaleSuccessCanInstallAnEngine()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let entered=expectation(description:"blocking SSH"),started=expectation(description:"start cancelled"),stopped=expectation(description:"stopped")
        let release=DispatchSemaphore(value:0)
        runtime.onStart={entered.fulfill();_ = release.wait(timeout:.now()+5)}
        runtime.onCancel={release.signal()}
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        loop.start{error in XCTAssertNotNil(error);started.fulfill()}
        await fulfillment(of:[entered],timeout:5)
        loop.stop{stopped.fulfill()};await fulfillment(of:[started,stopped],timeout:5)
        XCTAssertFalse(runtime.trace().contains("configure"));XCTAssertFalse(runtime.trace().contains("engine.start"))
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"stopped")
    }
    func testLateNetworkCallbackCannotReplaceOrStopTheNewSession()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock();runtime.deferNetwork=true
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        let cancelled=expectation(description:"old start cancelled")
        loop.start{error in XCTAssertNotNil(error);cancelled.fulfill()}
        // A worker barrier does not require the deferred network callback.
        await check(loop);XCTAssertEqual(runtime.pendingNetwork(),1)
        await stop(loop);await fulfillment(of:[cancelled],timeout:5)
        runtime.deferNetwork=false;await start(loop)
        let before=runtime.trace();runtime.completeNetwork();await check(loop)
        XCTAssertEqual(runtime.trace(),before);XCTAssertEqual(loop.snapshot()["phase"] as? String,"connected");await stop(loop)
    }
    func testPathChangeDuringNetworkSettingsDoesNotPublishStaleReadiness()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock();runtime.deferNetwork=true
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        let rejected=expectation(description:"old route refused")
        loop.start{error in XCTAssertNotNil(error);rejected.fulfill()}
        await check(loop);loop.networkChanged(online:true,identity:"wifi");loop.networkChanged(online:true,identity:"mobile")
        runtime.completeNetwork();await fulfillment(of:[rejected],timeout:5)
        XCTAssertFalse(runtime.trace().contains("engine.start"));XCTAssertEqual(loop.snapshot()["phase"] as? String,"failed")
    }
    func testPathChangeWhileStartingEngineRejectsOldTransport()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        runtime.beforeEngine={ [weak loop] in
            loop?.networkChanged(online:true,identity:"wifi")
            loop?.networkChanged(online:true,identity:"cellular")
        }
        let done=expectation(description:"stale engine refused")
        loop.start{error in XCTAssertNotNil(error);done.fulfill()}
        await fulfillment(of:[done],timeout:5)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"failed")
        XCTAssertTrue(runtime.trace().contains("ssh.stop"))
        XCTAssertFalse(runtime.engineRunning())
    }
    func testPathChangeDuringEngineRestartDoesNotReportConnected()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop)
        loop.networkChanged(online:true,identity:"wifi")
        runtime.engineExited()
        runtime.beforeEngine={ [weak loop] in loop?.networkChanged(online:true,identity:"cellular") }
        await check(loop)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"waiting_network")
        runtime.beforeEngine=nil
        await check(loop)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"connected")
        await stop(loop)
    }
    func testUnfinishedPacketEnginePreventsAnotherSessionFromStarting()async {
        let runtime=ProviderRuntimeStub(),clock=RecoveryClock()
        let loop=ProviderRecoveryLoop(runtime:runtime,automatic:false,now:clock.read)
        await start(loop);runtime.allowEngineStop=false;await stop(loop)
        XCTAssertEqual(loop.snapshot()["phase"] as? String,"blocked")
        let rejected=expectation(description:"new start refused")
        loop.start{error in XCTAssertNotNil(error);rejected.fulfill()};await fulfillment(of:[rejected],timeout:5)
        XCTAssertEqual(runtime.trace().filter{$0=="start.initial"}.count,1)
    }
}
