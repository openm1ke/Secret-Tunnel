package dev.secrettunnel.android

import android.os.SystemClock
import androidx.annotation.Keep
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import java.io.File

class TunnelApiBridgeTest {
    @Keep class LoopbackProtector {@Keep fun bindSshSocket(fd:Int)=fd>=0}
    private fun waitFor(condition:()->Boolean){val until=SystemClock.elapsedRealtime()+30_000;while(!condition()&&SystemClock.elapsedRealtime()<until)Thread.sleep(25);assertTrue(condition())}
    @Test fun monitorRetainsHealthAndOmitsUiDetails() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(context.packageName == "dev.secrettunnel.android.protectionlab")
        val full = TunnelApi.status()
        val monitor = TunnelApi.status(monitor = true)
        assertEquals(full.snapshot.phase, monitor.snapshot.phase)
        assertEquals(full.snapshot.error, monitor.snapshot.error)
        assertEquals(full.details.getString("error"), monitor.details.getString("error"))
        assertTrue(monitor.details.has("checks"))
        val transport = monitor.details.getJSONObject("transport")
        assertTrue(transport.has("rejected") && transport.has("server"))
        assertFalse(transport.has("ssh"))
        assertFalse(monitor.details.has("logs"))
        assertTrue(full.details.has("logs"))
        assertTrue(monitor.details.toString().length < full.details.toString().length)
    }

    @Test fun liveStartDnsAndWorkerExitUseTypedEventsWithoutStatusPolling() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val fixture=File(context.filesDir,"drive-qa/server.json");assumeTrue("Disposable loopback fixture required",fixture.isFile)
        val config=JSONObject(fixture.readText());assertEquals("127.0.0.1",config.getString("host"));assertTrue(config.getString("user").startsWith("stdriveqa"))
        config.put("socks_port",13092).put("new_session",true)
        val values=java.util.concurrent.CopyOnWriteArrayList<CoreSnapshot>()
        val events=CoreSessionEvents{values.add(it)}
        try {
            TunnelApi.stop();waitFor{values.any{it.phase==CorePhase.STOPPED}}
            TunnelApi.start(config.toString(),LoopbackProtector())
            val status=TunnelApi.status();assertTrue("Unexpected phase: ${status.snapshot.phase}",status.running);assertNotNull(status.snapshot.activeDns)
            waitFor{values.any{it.phase==CorePhase.CONNECTED}}
            java.net.Socket("127.0.0.1",13092).use{socket->socket.soTimeout=5000;socket.getOutputStream().write(byteArrayOf(5,1,0));assertEquals(5,socket.getInputStream().read());assertEquals(0,socket.getInputStream().read())}
            assertEquals("1.1.1.1",TunnelApi.validateDns(CoreDnsPolicy("1.1.1.1",CoreDomainDns.SYSTEM,null)).resolver)
            assertTrue(TunnelApi.check(config.toString()).isNotBlank())
            java.net.Socket("127.0.0.1",32023).use{it.getOutputStream().write("drop\n".toByteArray());it.getInputStream().read()}
            // No status call wakes the failure notification: it comes from the Rust worker.
            waitFor{values.any{it.phase==CorePhase.FAILED}}
            TunnelApi.stop();waitFor{values.lastOrNull()?.phase==CorePhase.STOPPED}
            waitFor{runCatching{java.net.Socket().use {socket->socket.connect(java.net.InetSocketAddress("127.0.0.1",32022),500);socket.soTimeout=500;socket.getInputStream().read()=='S'.code}}.getOrDefault(false)}
            config.put("new_session",false)
            TunnelApi.start(config.toString(),LoopbackProtector())
            assertTrue(TunnelApi.status().running)
            // Intermediate phases can be coalesced; a new generation must be observed.
            waitFor{values.lastOrNull()?.phase==CorePhase.CONNECTED}
            assertTrue(values.last().generation>status.snapshot.generation)
        }finally{TunnelApi.stop();events.close()}
    }
}
