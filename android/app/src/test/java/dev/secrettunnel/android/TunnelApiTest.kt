package dev.secrettunnel.android

import org.junit.Test
import org.junit.Assert.*
import org.json.JSONObject

class TunnelApiTest {
    @Test fun allLifecycleSnapshotsDecodeWithTheSameDnsPolicy() {
        val raw=javaClass.classLoader!!.getResourceAsStream("session-contract.json")!!.bufferedReader().use{it.readText()}
        val values=JSONObject(raw).getJSONArray("snapshots")
        val phases=mutableSetOf<CorePhase>()
        for(i in 0 until values.length()){
            val snapshot=CoreSnapshot.decode(values.getJSONObject(i));phases.add(snapshot.phase)
            assertEquals(4294967297L,snapshot.rx);assertEquals("dns.adguard-dns.com",snapshot.configuredDns!!.tls!!.serverName)
            assertEquals(snapshot.phase==CorePhase.CONNECTED,snapshot.activeDns!=null)
        };assertEquals(CorePhase.entries.toSet(),phases)
    }
    @Test fun malformedAndFutureRepliesFailClosed() {
        assertEquals(DriveErrorCode.INTERNAL,assertThrows(DriveFailure::class.java){TunnelApi.decode("{}")}.code)
        assertEquals(DriveErrorCode.UNSUPPORTED_VERSION,assertThrows(DriveFailure::class.java){TunnelApi.decode("{\"version\":2}")}.code)
    }
}
