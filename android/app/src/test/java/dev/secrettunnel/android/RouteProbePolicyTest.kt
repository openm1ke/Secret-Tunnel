package dev.secrettunnel.android

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class RouteProbePolicyTest {
    @Test fun only_an_established_failed_primary_chain_can_prefer_a_reserve() {
        val failed = CoreSnapshot(1, 1, 3, CorePhase.FAILED, 0, 0, null, null, null,
            CoreErrorCode.TRANSPORT_HEARTBEAT_TIMEOUT)
        fun prefer(snapshot: CoreSnapshot = failed, current: Boolean = true,
                   established: Boolean = true, hops: Int = 2, reserve: Boolean = true) =
            RouteProbePolicy.preferReserve(snapshot, current, established, hops, reserve)
        assertTrue(prefer())
        assertFalse(prefer(current = false))
        assertFalse(prefer(established = false))
        assertFalse(prefer(hops = 1))
        assertFalse(prefer(reserve = false))
        for (phase in CorePhase.entries.filter { it != CorePhase.FAILED })
            assertFalse(prefer(failed.copy(phase = phase)))
        for (error in CoreErrorCode.entries.filter { it != failed.error })
            assertFalse(prefer(failed.copy(error = error)))
        assertFalse(prefer(failed.copy(error = null)))
    }

    private fun report(at:Int,tcp:String="passed",udp:String="passed",ipv6:String="failed")=JSONObject("""{"checks":{"report":{"checked_at":$at,"tcp":{"status":"$tcp","detail":"timeout"},"udp":{"status":"$udp"},"dns":{"status":"passed"},"ipv6":{"status":"$ipv6"}}}}""")
    @Test fun polling_a_failed_report_is_not_another_failure_and_ipv6_is_optional(){
        val policy=RouteProbePolicy();policy.reset(0)
        assertFalse(policy.due(29999));assertTrue(policy.due(30000));assertFalse(policy.due(30001))
        assertNull(policy.result(report(1,tcp="failed")))
        repeat(30){assertNull(policy.result(report(1,tcp="failed")))}
        assertNull(policy.result(report(2)))
        assertNull(policy.result(report(3,udp="failed")))
        assertNotNull(policy.result(report(4,tcp="failed")))
        policy.reset(50000);assertNull(policy.result(report(5,tcp="failed")))
    }
}
